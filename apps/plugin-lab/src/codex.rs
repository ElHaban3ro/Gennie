use crate::{ActivityLog, Browser, Generation, Method, bundle};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const TIME_LIMIT: Duration = Duration::from_secs(300);
pub const WEB_ACCESS_MARKER: &str = "MCP del navegador: lab_browser";
pub const CA2WEB_DOM_ACCESS: &str = "Inspección puntual del DOM: browser_find y browser_read";
pub const TOOL_ACCESS: &[(&str, &str)] = &[
    ("Playwright / Patchright", "Disponible"),
    ("Capturas de pestaña", "Disponible"),
    ("Lectura del DOM", "Disponible"),
    ("Navegación, acciones y red", "Disponible"),
    ("Terminal y navegador nativo", "Desactivados"),
];
pub const HISTORICAL_TOOL_ACCESS: &[(&str, &str)] = &[
    ("Playwright / navegador", "Desactivado"),
    ("Capturas de pantalla", "Desactivadas"),
    ("Lectura del DOM", "Desactivada"),
    ("Terminal y comandos", "Desactivados"),
];

const DISABLED_FEATURES: &[&str] = &[
    "shell_tool",
    "unified_exec",
    "hooks",
    "plugins",
    "apps",
    "computer_use",
    "browser_use",
    "browser_use_external",
    "skill_mcp_dependency_install",
    "memories",
];

pub(crate) fn full_prompt(instructions: &str, request: &str) -> String {
    use std::fmt::Write;
    let mut prompt = format!("{instructions}\n\nHerramientas durante esta generación:\n");
    for (tool, access) in TOOL_ACCESS {
        let _ = writeln!(prompt, "- {tool}: {access}.");
    }
    let _ = write!(
        prompt,
        "\n{WEB_ACCESS_MARKER}. Usa browser_open para preparar la pestaña, browser_navigate para navegar, browser_snapshot y browser_read para inspeccionar el DOM y browser_screenshot para observar la interfaz. Investiga con el perfil del banco, comprueba los selectores que uses y, si la cuenta requiere acceso, indica que el usuario puede abrir el navegador con B e iniciar sesión. Usa el MCP solo para explorar y confirmar elementos del sitio. El JSON y el JavaScript se guardan en el banco para que el usuario los revise y ejecute.\n\nSolicitud:\n"
    );
    prompt.push_str(request);
    prompt
}

pub fn has_browser_access(prompt: &str) -> bool {
    prompt
        .split_once("\n\nSolicitud:\n")
        .is_some_and(|(instructions, _)| {
            instructions
                .lines()
                .any(|line| line.starts_with(WEB_ACCESS_MARKER))
        })
}

pub(crate) fn ca2web_prompt(common: &str, request: &str) -> String {
    let analysis = gennie_ca2web::INSTRUCTIONS.trim();
    let build = gennie_ca2web::BUILD_INSTRUCTIONS.trim();
    format!(
        "{common}\n\n{analysis}\n\n{build}\n\nCompleta el análisis y la generación en esta misma sesión. La envoltura de entrega indicada por Ca2Web se aplica a la respuesta final.\n{WEB_ACCESS_MARKER}. Apertura, navegación y captura: browser_open, browser_navigate y browser_screenshot.\n{CA2WEB_DOM_ACCESS}, solo después de capturar la última vista.\n\nSolicitud:\n{request}"
    )
}

#[derive(Clone)]
pub struct Codex {
    model: String,
    browser: Browser,
}

#[derive(Clone, Copy)]
pub(crate) enum BrowserMode {
    Exploration,
    Analysis,
    Disabled,
}

pub(crate) struct CodexOutput {
    pub data: Vec<u8>,
    pub capture: Option<crate::browser::CapturedAnalysis>,
}

impl Codex {
    pub const DEFAULT_MODEL: &str = "gpt-6.2-sol";

    pub fn new(model: String, browser: Browser) -> crate::Result<Self> {
        if model.is_empty()
            || model.len() > 80
            || !model
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-/".contains(&byte))
            || model.starts_with('-')
        {
            return Err("Identificador de modelo Codex inválido".into());
        }
        Ok(Self { model, browser })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    pub fn browser(&self) -> &Browser {
        &self.browser
    }

    pub(crate) fn generate(
        &self,
        full_prompt: String,
        cancelled: &AtomicBool,
        activity: &ActivityLog,
    ) -> Generation {
        let start = Instant::now();
        activity.record("Banco", "Preparando Codex independiente y el navegador");
        let outcome = self
            .invoke(
                BrowserMode::Exploration,
                &full_prompt,
                cancelled,
                start,
                activity,
            )
            .map(|output| output.data)
            .map_err(|problem| problem.to_string());
        Generation {
            ca2web: None,
            method: Method::Codex,
            model: self.model.clone(),
            duration_ms: i64::try_from(start.elapsed().as_millis()).unwrap_or(i64::MAX),
            full_prompt,
            outcome,
        }
    }

    pub(crate) fn invoke(
        &self,
        mode: BrowserMode,
        prompt: &str,
        cancelled: &AtomicBool,
        start: Instant,
        activity: &ActivityLog,
    ) -> io::Result<CodexOutput> {
        let scratch = Scratch::new()
            .map_err(|_| io::Error::other("No se pudo preparar el espacio de Codex"))?;
        let input = scratch.0.join("input.txt");
        let output = scratch.0.join("plugin.json");
        fs::write(&input, prompt).map_err(|_| io::Error::other("No se pudo preparar el prompt"))?;
        let stdin = File::open(input).map_err(|_| io::Error::other("No se pudo leer el prompt"))?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::other("Cancelado"));
        }
        if start.elapsed() >= TIME_LIMIT {
            return Err(io::Error::other("Codex superó el límite de 5 minutos"));
        }
        let web = if matches!(mode, BrowserMode::Disabled) {
            None
        } else {
            self.browser
                .check_runtime()
                .map_err(|error| io::Error::other(error.to_string()))?;
            let web = if matches!(mode, BrowserMode::Analysis) {
                self.browser.serve_analysis(activity)
            } else {
                self.browser.serve(activity)
            }
            .map_err(|_| io::Error::other("No se pudo iniciar el MCP de navegador del banco"))?;
            activity.record("Banco", "Preparó el MCP lab_browser");
            Some(web)
        };
        let mut child = Command::new("codex");
        child
            .current_dir(&scratch.0)
            .args([
                "-a",
                "never",
                "exec",
                "--ephemeral",
                "--json",
                "--ignore-user-config",
                "--ignore-rules",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "-c",
                "web_search=\"disabled\"",
                "-c",
                "mcp_servers={}",
                "--model",
                &self.model,
            ])
            .args(
                DISABLED_FEATURES
                    .iter()
                    .flat_map(|feature| ["--disable", *feature]),
            );
        if let Some(web) = &web {
            let config = web.config().map_err(|_| {
                io::Error::other("No se pudo configurar el MCP de navegador del banco")
            })?;
            child.args(["-c", &config]);
        }
        child
            .arg("--output-last-message")
            .arg(&output)
            .arg("-")
            .stdin(stdin)
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = OwnedChild(child.spawn().map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                io::Error::other("Codex CLI no está en PATH")
            } else {
                io::Error::other("No se pudo iniciar Codex CLI")
            }
        })?);
        let stdout = child
            .0
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("Falta la salida de Codex CLI"))?;
        let observer = activity.clone();
        let reader = thread::Builder::new()
            .name("plugin-lab-codex-events".into())
            .spawn(move || {
                if observer.read_codex(BufReader::new(stdout)).is_err() {
                    observer.record("Banco", "Se interrumpió la lectura de actividad de Codex");
                }
            })?;
        let result = wait_for_exit(&mut child, cancelled, start);
        drop(child);
        reader
            .join()
            .map_err(|_| io::Error::other("Falló el lector de actividad de Codex"))?;
        result?;
        let capture = web
            .as_ref()
            .and_then(crate::browser::WebSession::captured_analysis);
        if matches!(mode, BrowserMode::Analysis) && capture.is_none() {
            return Err(io::Error::other(
                "Ca2Web terminó sin una captura de la página de destino",
            ));
        }
        if matches!(mode, BrowserMode::Exploration) {
            activity.record("Banco", "Recibiendo el manifiesto del candidato");
        }
        let mut data = Vec::new();
        if let Ok(file) = File::open(output) {
            file.take(bundle::OUTPUT_LIMIT as u64 + 1)
                .read_to_end(&mut data)?;
        }
        Ok(CodexOutput { data, capture })
    }
}

fn wait_for_exit(child: &mut OwnedChild, cancelled: &AtomicBool, start: Instant) -> io::Result<()> {
    loop {
        if let Some(status) = child
            .0
            .try_wait()
            .map_err(|_| io::Error::other("Se perdió la conexión con Codex CLI"))?
        {
            return if status.success() {
                Ok(())
            } else {
                Err(io::Error::other(format!(
                    "Codex CLI terminó con {status}. Revisa la sesión de Codex y el modelo seleccionado."
                )))
            };
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::other("Cancelado"));
        }
        if start.elapsed() >= TIME_LIMIT {
            return Err(io::Error::other("Codex superó el límite de 5 minutos"));
        }
        thread::sleep(Duration::from_millis(75));
    }
}

struct OwnedChild(Child);

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new() -> io::Result<Self> {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        let root = fs::canonicalize(std::env::temp_dir())?;
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        loop {
            let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let dir = root.join(format!(
                "gennie-plugin-lab-{}-{stamp}-{sequence}",
                std::process::id()
            ));
            match builder.create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
