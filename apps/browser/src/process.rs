use gennie_core::Result;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Debug)]
pub(crate) struct BrowserResponseTimeout;

impl std::fmt::Display for BrowserResponseTimeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "El navegador dejó de responder; comprueba el efecto antes de repetir la operación",
        )
    }
}

impl std::error::Error for BrowserResponseTimeout {}

// La URL data: del helper no resuelve imports relativos. Identificar cada
// módulo por su ruta permite cambiar su lista de símbolos sin romper el arranque.
fn worker_source() -> String {
    let plugins = inline_module(
        include_str!("plugins.mjs"),
        "workflow.mjs",
        include_str!("workflow.mjs"),
    );
    let plugins = inline_module(&plugins, "read-flow.mjs", include_str!("read-flow.mjs"));
    let worker = inline_module(include_str!("worker.mjs"), "plugins.mjs", &plugins);
    inline_module(&worker, "popups.mjs", include_str!("popups.mjs"))
}

fn inline_module(source: &str, module: &str, contents: &str) -> String {
    let import_path = format!(" from './{module}';");
    let mut result = String::with_capacity(source.len() + contents.len());
    for line in source.lines() {
        let trimmed = line.trim();
        result.push_str(
            if trimmed.starts_with("import ") && trimmed.ends_with(&import_path) {
                contents
            } else {
                line
            },
        );
        result.push('\n');
    }
    result
}

fn worker_arguments(command: &mut Command, runtime: &Path, profile: &Path, mut source: &str) {
    // Linux limita el tamaño de cada argumento aunque el total esté dentro de ARG_MAX.
    const CHUNK_BYTES: usize = 32 * 1024;
    command
        .args([
            "--input-type=module",
            "--eval",
            "const source = process.argv.splice(4).join(''); await import('data:text/javascript;base64,' + Buffer.from(source).toString('base64'));",
            "--",
        ])
        .arg(runtime)
        .arg(profile)
        .arg("--gennie-browser-worker");
    while source.len() > CHUNK_BYTES {
        let (chunk, remaining) = source.split_at(source.floor_char_boundary(CHUNK_BYTES));
        command.arg(chunk);
        source = remaining;
    }
    command.arg(source);
}

const LIMIT: usize = 128 * 1024;
const RESPONSE_LIMIT: usize = 4 * 1024 * 1024;
const PLUGIN_RESPONSE_TIMEOUT_SECS: u64 = gennie_mcp::MAX_TOOL_EXECUTION_SECS;
type Pending = Arc<Mutex<HashMap<u64, SyncSender<Value>>>>;

pub struct Session {
    child: Mutex<Child>,
    input: Mutex<Option<ChildStdin>>,
    pending: Pending,
    legacy_replies: Mutex<Receiver<Value>>,
    legacy_gate: Mutex<()>,
    legacy: bool,
    next_id: AtomicU64,
    reader: Mutex<Option<JoinHandle<()>>>,
    closed: AtomicBool,
    healthy: Arc<AtomicBool>,
    restore_warning: Arc<AtomicBool>,
    cleanup_warning: Arc<AtomicBool>,
}
pub(crate) fn checked_runtime(runtime_root: &Path) -> Result<PathBuf> {
    if !runtime_root.is_absolute() {
        return Err("No se encuentra el directorio de datos de Gennie".into());
    }
    let runtime = runtime_root.join("runtime-patchright-1.64.2");
    if !runtime.join("node").is_file()
        || !runtime
            .join("Gennie Web.app/Contents/MacOS/Google Chrome for Testing")
            .is_file()
        || !runtime
            .join("node_modules/patchright/package.json")
            .is_file()
    {
        return Err("Falta preparar Patchright. Ejecuta scripts/setup_browser.sh y vuelve a abrir el navegador".into());
    }
    Ok(runtime)
}

impl Session {
    pub fn start(
        root: &Path,
        profile: &Path,
        runtime_root: &Path,
        preserve_visible_scopes: bool,
    ) -> Result<Arc<Self>> {
        if !root.is_absolute() || !profile.is_absolute() {
            return Err("No se encuentra el directorio de datos del navegador".into());
        }
        let runtime = checked_runtime(runtime_root)?;
        let mut command = Command::new(runtime.join("node"));
        worker_arguments(&mut command, &runtime, profile, &worker_source());
        let child = command
            .env("GENNIE_BROWSER_STORAGE_ROOT", root)
            .env(
                "GENNIE_BROWSER_KEEP_VISIBLE",
                if preserve_visible_scopes { "1" } else { "0" },
            )
            .env("PLAYWRIGHT_BROWSERS_PATH", runtime_root.join("browsers"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map_err(|_| "No se pudo iniciar el runtime de Patchright")?;
        Self::from_child(child, false)
    }
    fn from_child(mut child: Child, legacy: bool) -> Result<Arc<Self>> {
        let input = child.stdin.take();
        let output = child.stdout.take().ok_or("Falta el canal del navegador")?;
        let (legacy_tx, legacy_replies) = mpsc::sync_channel(2);
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let reader_pending = pending.clone();
        let healthy = Arc::new(AtomicBool::new(true));
        let reader_healthy = healthy.clone();
        let restore_warning = Arc::new(AtomicBool::new(false));
        let reader_warning = restore_warning.clone();
        let cleanup_warning = Arc::new(AtomicBool::new(false));
        let reader_cleanup = cleanup_warning.clone();
        let reader = match std::thread::Builder::new()
            .name("gennie-browser-output".into())
            .spawn(move || {
                let mut reader = BufReader::new(output);
                loop {
                    let mut line = Vec::new();
                    let value: Value = match reader
                        .by_ref()
                        .take((RESPONSE_LIMIT + 1) as u64)
                        .read_until(b'\n', &mut line)
                    {
                        Ok(n) if n > 0 && n <= RESPONSE_LIMIT => {
                            match serde_json::from_slice(&line) {
                                Ok(value) => value,
                                Err(_) => break,
                            }
                        }
                        _ => break,
                    };
                    if legacy {
                        if legacy_tx.send(value).is_err() {
                            break;
                        }
                    } else {
                        if value["event"] == "restore_failed" {
                            reader_warning.store(true, Ordering::Release);
                            continue;
                        }
                        if value["event"] == "cleanup_pending" {
                            reader_cleanup.store(true, Ordering::Release);
                            continue;
                        }
                        let Some(id) = value["request_id"].as_u64() else {
                            break;
                        };
                        let Some(result) = value.get("result") else {
                            break;
                        };
                        if let Ok(mut pending) = reader_pending.lock() {
                            if let Some(sender) = pending.remove(&id) {
                                let _ = sender.send(result.clone());
                            }
                        } else {
                            break;
                        }
                    }
                }
                reader_healthy.store(false, Ordering::Release);
                if let Ok(mut pending) = reader_pending.lock() {
                    pending.clear();
                }
            }) {
            Ok(reader) => reader,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.into());
            }
        };
        Ok(Arc::new(Self {
            child: Mutex::new(child),
            input: Mutex::new(input),
            pending,
            legacy_replies: Mutex::new(legacy_replies),
            legacy_gate: Mutex::new(()),
            legacy,
            next_id: AtomicU64::new(1),
            reader: Mutex::new(Some(reader)),
            closed: AtomicBool::new(false),
            healthy,
            restore_warning,
            cleanup_warning,
        }))
    }
    #[cfg(test)]
    pub(super) fn node_fixture(script: &str, root: &Path) -> Arc<Self> {
        let child = Command::new("node")
            .args(["--input-type=module", "--eval", script])
            .env(
                "GENNIE_WEB_PLUGIN_MODULE",
                Path::new(env!("CARGO_MANIFEST_DIR")).join("src/plugins.mjs"),
            )
            .env("GENNIE_WEB_FIXTURE_ROOT", root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        Self::from_child(child, true).unwrap()
    }
    #[cfg(test)]
    pub(super) fn scripted(script: &str, log: &Path) -> Arc<Self> {
        let child = Command::new("/bin/sh")
            .args(["-c", script])
            .env("GENNIE_WEB_FIXTURE_LOG", log)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        Self::from_child(child, true).unwrap()
    }
    #[cfg(test)]
    pub(super) fn multiplex_fixture(script: &str) -> Arc<Self> {
        let child = Command::new("node")
            .args(["--input-type=module", "--eval", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        Self::from_child(child, false).unwrap()
    }
    pub fn exited(&self) -> bool {
        self.child
            .lock()
            .map_or(true, |mut child| !matches!(child.try_wait(), Ok(None)))
    }
    pub fn is_usable(&self) -> bool {
        self.healthy.load(Ordering::Acquire)
            && self.input.lock().is_ok_and(|input| input.is_some())
            && !self.exited()
    }
    pub fn take_restore_warning(&self) -> bool {
        self.restore_warning.swap(false, Ordering::AcqRel)
    }
    pub fn take_cleanup_warning(&self) -> bool {
        self.cleanup_warning.swap(false, Ordering::AcqRel)
    }
    pub fn request_with_context(
        &self,
        value: &Value,
        context: &gennie_mcp::CallContext,
    ) -> Result<Value> {
        context.check()?;
        let _legacy_guard = if self.legacy {
            Some(
                self.legacy_gate
                    .lock()
                    .map_err(|_| "Canal de navegador inválido")?,
            )
        } else {
            None
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if id > 9_007_199_254_740_991 {
            return Err("Se agotaron los identificadores del navegador".into());
        }
        let (sender, receiver) = mpsc::sync_channel(1);
        let request = if self.legacy {
            value.clone()
        } else {
            json!({"request_id":id,"request":value})
        };
        let mut line = serde_json::to_vec(&request)?;
        if line.len() > LIMIT - 1 {
            return Err("Petición de navegador demasiado grande".into());
        }
        line.push(b'\n');
        if !self.legacy {
            self.pending
                .lock()
                .map_err(|_| "Canal de navegador inválido")?
                .insert(id, sender);
        }
        struct Reservation<'a> {
            id: u64,
            pending: &'a Pending,
        }
        impl Drop for Reservation<'_> {
            fn drop(&mut self) {
                if let Ok(mut pending) = self.pending.lock() {
                    pending.remove(&self.id);
                }
            }
        }
        let _reservation = Reservation {
            id,
            pending: &self.pending,
        };
        {
            let mut input = self
                .input
                .lock()
                .map_err(|_| "Canal de navegador inválido")?;
            let stream = input.as_ref().ok_or("El navegador está cerrado")?;
            if let Err(error) =
                gennie_mcp::write_cancellable(stream, &line, context, Duration::from_secs(12))
            {
                input.take();
                return Err(error);
            }
        }
        let deadline = Instant::now()
            + Duration::from_secs(
                if value["method"] == "plugin_run" || value["method"] == "candidate" {
                    PLUGIN_RESPONSE_TIMEOUT_SECS
                } else {
                    12
                },
            );
        let legacy = if self.legacy {
            Some(
                self.legacy_replies
                    .lock()
                    .map_err(|_| "Canal de navegador inválido")?,
            )
        } else {
            None
        };
        let response = loop {
            if context.is_cancelled() {
                if self.legacy {
                    self.input
                        .lock()
                        .map_err(|_| "Canal de navegador inválido")?
                        .take();
                } else if let Ok(mut input) = self.input.lock()
                    && let Some(stream) = input.as_ref()
                {
                    let line = format!("{{\"cancel_request_id\":{id}}}\n");
                    if gennie_mcp::write_cancellable(
                        stream,
                        line.as_bytes(),
                        &gennie_mcp::CallContext::default(),
                        Duration::from_secs(1),
                    )
                    .is_err()
                    {
                        input.take();
                    }
                }
                return Err(Box::new(gennie_mcp::Cancelled));
            }
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50));
            if wait.is_zero() {
                if self.legacy {
                    self.input
                        .lock()
                        .map_err(|_| "Canal de navegador inválido")?
                        .take();
                } else if let Ok(mut input) = self.input.lock()
                    && let Some(stream) = input.as_ref()
                {
                    let line = format!("{{\"cancel_request_id\":{id}}}\n");
                    if gennie_mcp::write_cancellable(
                        stream,
                        line.as_bytes(),
                        &gennie_mcp::CallContext::default(),
                        Duration::from_secs(1),
                    )
                    .is_err()
                    {
                        input.take();
                    }
                }
                return Err(BrowserResponseTimeout.into());
            }
            let result = if let Some(legacy) = &legacy {
                legacy.recv_timeout(wait)
            } else {
                receiver.recv_timeout(wait)
            };
            match result {
                Ok(value) => {
                    context.check()?;
                    break value;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(
                        "El navegador dejó de responder; el resultado de la acción es incierto"
                            .into(),
                    );
                }
            }
        };
        if let Some(error) = response["error"].as_str() {
            return Ok(json!({"error":error,"code":response["code"],"ok":false}));
        }
        Ok(response)
    }
    pub fn close(&self) -> Result<()> {
        if self.closed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        self.input
            .lock()
            .map_err(|_| "Canal de navegador inválido")?
            .take();
        // El worker concede hasta 30 s a Chromium para cerrar el perfil.
        let deadline = Instant::now() + Duration::from_secs(35);
        while !self.exited() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let forced = !self.exited();
        let mut child = self
            .child
            .lock()
            .map_err(|_| "Proceso de navegador inválido")?;
        if forced {
            let _ = Command::new("/bin/kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .status();
            let _ = child.kill();
        }
        let status = child.wait()?;
        drop(child);
        if let Some(reader) = self
            .reader
            .lock()
            .map_err(|_| "Lector de navegador inválido")?
            .take()
        {
            let _ = reader.join();
        }
        if forced {
            return Err("El navegador requirió cierre forzado; la última escritura del perfil no está confirmada".into());
        }
        if !status.success() {
            return Err(
                "El navegador terminó con error; la última escritura del perfil no está confirmada"
                    .into(),
            );
        }
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_source_above_the_linux_argument_limit_keeps_utf8_and_runtime_arguments() {
        let unicode = "🙂".repeat(40_000);
        let source = format!("// {unicode}\nconsole.log(JSON.stringify(process.argv.slice(1)));");
        let mut command = Command::new("node");
        worker_arguments(
            &mut command,
            Path::new("/runtime de prueba"),
            Path::new("/perfil de prueba"),
            &source,
        );
        let output = command.output().unwrap();
        assert!(output.status.success(), "Node no pudo cargar el worker");
        assert_eq!(
            serde_json::from_slice::<Value>(&output.stdout).unwrap(),
            json!([
                "/runtime de prueba",
                "/perfil de prueba",
                "--gennie-browser-worker"
            ])
        );
    }

    #[test]
    fn cancellation_is_forwarded_to_the_browser_process() {
        let session = Session::multiplex_fixture(
            r#"
import {createInterface} from 'node:readline';
let pending, cancelled = false;
for await (const line of createInterface({input:process.stdin})) {
  const data=JSON.parse(line);
  if (data.cancel_request_id !== undefined) { cancelled = data.cancel_request_id === pending; continue; }
  if (data.request.value === 'slow') { pending=data.request_id; continue; }
  console.log(JSON.stringify({request_id:data.request_id,result:{cancelled,ready:pending !== undefined}}));
}
"#,
        );
        let first = session.clone();
        let context = gennie_mcp::CallContext::default();
        let cancel = context.clone();
        let thread = std::thread::spawn(move || {
            first.request_with_context(&json!({"value":"slow"}), &context)
        });
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let response = session
                .request_with_context(
                    &json!({"value":"check"}),
                    &gennie_mcp::CallContext::default(),
                )
                .unwrap();
            if response["ready"] == true {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "La petición no llegó al navegador"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        cancel.cancel();
        assert!(
            thread
                .join()
                .unwrap()
                .unwrap_err()
                .is::<gennie_mcp::Cancelled>()
        );
        let result = session
            .request_with_context(
                &json!({"value":"check"}),
                &gennie_mcp::CallContext::default(),
            )
            .unwrap();
        assert_eq!(result["cancelled"], true);
        session.close().unwrap();
    }
    #[test]
    fn multiplex_matches_out_of_order_results_and_cancellation_keeps_session_usable() {
        let session = Session::multiplex_fixture(
            r#"
import {createInterface} from 'node:readline';
for await (const line of createInterface({input:process.stdin})) {
  const {request_id,request,cancel_request_id} = JSON.parse(line);
  if (cancel_request_id !== undefined) continue;
  if (request.value === 'notify') { console.log(JSON.stringify({event:'restore_failed'})); console.log(JSON.stringify({event:'cleanup_pending'})); }
  setTimeout(() => console.log(JSON.stringify({request_id,result:{value:request.value}})), request.delay);
}
"#,
        );
        let first = session.clone();
        let cancelled = gennie_mcp::CallContext::default();
        let cancel = cancelled.clone();
        let (sent, entered) = mpsc::channel();
        let slow = std::thread::spawn(move || {
            sent.send(()).unwrap();
            first.request_with_context(&json!({"value":"slow","delay":300}), &cancelled)
        });
        entered.recv().unwrap();
        std::thread::sleep(Duration::from_millis(80));
        let fast = session
            .request_with_context(
                &json!({"value":"fast","delay":0}),
                &gennie_mcp::CallContext::default(),
            )
            .unwrap();
        assert_eq!(fast["value"], "fast");
        cancel.cancel();
        assert!(
            slow.join()
                .unwrap()
                .unwrap_err()
                .is::<gennie_mcp::Cancelled>()
        );
        std::thread::sleep(Duration::from_millis(350));
        let next = session
            .request_with_context(
                &json!({"value":"next","delay":0}),
                &gennie_mcp::CallContext::default(),
            )
            .unwrap();
        assert_eq!(next["value"], "next");
        let notify = session
            .request_with_context(
                &json!({"value":"notify","delay":0}),
                &gennie_mcp::CallContext::default(),
            )
            .unwrap();
        assert_eq!(notify["value"], "notify");
        assert!(session.take_restore_warning());
        assert!(!session.take_restore_warning());
        assert!(session.take_cleanup_warning());
        assert!(!session.take_cleanup_warning());
        assert!(session.is_usable());
        session.close().unwrap();
    }
}
