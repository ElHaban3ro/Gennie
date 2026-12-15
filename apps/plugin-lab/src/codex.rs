use crate::{ActivityLog, Browser, Generation, Method, bundle};
use std::{
    fs::{self, File},
    io::{self, BufReader, Read},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const TIME_LIMIT: Duration = Duration::from_secs(300);
const TIMEOUT_MESSAGE: &str = "Codex superó el límite de 5 minutos";
const TRIAL_TIMEOUT: &str = "Ca2Web pasó 5 minutos sin iniciar ni terminar una prueba";
const DELIVERY_SCHEMA: &str = r#"{
  "type":"object","additionalProperties":false,
  "properties":{"test_id":{"type":"integer"},"blocked_reason":{"type":["string","null"]}},
  "required":["test_id","blocked_reason"]
}"#;
const CHECK_SCHEMA: &str = r#"{
  "type":"object","additionalProperties":false,
  "properties":{"status":{"type":"string","enum":["match","mismatch","inconclusive"]},"detail":{"type":"string"}},
  "required":["status","detail"]
}"#;
const BOSS_PLAN_SCHEMA: &str = r#"{
  "type": "object",
  "additionalProperties": false,
  "required": ["status", "summary", "observation_id", "functions"],
  "properties": {
    "status": {"type": "string", "enum": ["ready", "blocked"]},
    "summary": {"type": "string"},
    "observation_id": {"type": ["integer", "null"]},
    "functions": {
      "type": "array",
      "items": {
        "type": "object",
        "additionalProperties": false,
        "required": ["name", "objective"],
        "properties": {
          "name": {"type": "string"},
          "objective": {"type": "string"}
        }
      }
    }
  }
}"#;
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

// Solo se fija un identificador inequívoco. Una petición en prosa puede
// describir una acción sin definir el nombre público de la función.
pub(crate) fn requested_name(request: &str) -> Option<&str> {
    let mut found = None;
    let lower = request.to_ascii_lowercase();
    for marker in [
        "función llamada ",
        "función denominada ",
        "función con nombre exacto ",
        "crea solo ",
        "crea únicamente ",
    ] {
        for (offset, _) in lower.match_indices(marker) {
            if lower[..offset].ends_with(char::is_alphanumeric) {
                continue;
            }
            let tail = request[offset + marker.len()..].trim_start();
            let quoted = tail.starts_with(['`', '"', '«', '\'']);
            let tail = tail.trim_start_matches(['`', '"', '«', '\'']);
            let end = tail
                .find(|c: char| !c.is_alphanumeric() && c != '_')
                .unwrap_or(tail.len());
            let name = &tail[..end];
            if tail[end..].starts_with('-')
                || (quoted && !tail[end..].starts_with(['`', '"', '»', '\'']))
            {
                continue;
            }
            if marker.starts_with("crea ")
                && !tail[end..]
                    .trim_start_matches(['`', '"', '»', '\''])
                    .starts_with(", una función")
            {
                continue;
            }
            if !gennie_browser::routines::identifier(name)
                || (!quoted && matches!(name, "una" | "la" | "para" | "que" | "de"))
            {
                continue;
            }
            if found.is_some_and(|previous| previous != name) {
                return None;
            }
            found = Some(name);
        }
    }
    found
}

#[test]
fn explicit_names_do_not_match_free_text_or_ambiguous_requests() {
    assert_eq!(
        requested_name("En https://example.org crea solo consultar, una función de lectura"),
        Some("consultar")
    );
    assert_eq!(
        requested_name("Una función llamada `listar_tareas` para hoy"),
        Some("listar_tareas")
    );
    assert_eq!(requested_name("Crea solo una función para leer"), None);
    assert_eq!(
        requested_name("función llamada leer y función llamada editar"),
        None
    );
    assert_eq!(requested_name("función llamada LÉER"), None);
    assert_eq!(requested_name("Devuelve el nombre exacto del país"), None);
    assert_eq!(requested_name("función llamada `leer datos`"), None);
    assert_eq!(requested_name("función llamada buscar-notas"), None);
}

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
    if let Some(name) = requested_name(request) {
        let _ = write!(
            prompt,
            "\nEl identificador público solicitado es {name}. Consérvalo literalmente."
        );
    }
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
        "{common}\n\n{analysis}\n\n{build}\n\nCompleta el análisis y la generación en esta misma sesión. El manifiesto lab-js-v1 del prompt común va exclusivamente en la herramienta ca2web_test. Tu respuesta final es el recibo de Ca2Web con test_id y blocked_reason.\n{WEB_ACCESS_MARKER}. Apertura, navegación y captura: browser_open, browser_navigate y browser_screenshot.\n{CA2WEB_DOM_ACCESS}, solo después de capturar la última vista.\n\nSolicitud:\n{request}"
    )
}

#[derive(Clone)]
pub struct Codex {
    model: String,
    effort: Option<String>,
    browser: Browser,
    delegation: Option<(String, String)>,
}

pub(crate) enum BrowserMode<'a> {
    Exploration,
    Analysis(crate::browser::WebSession, &'a std::sync::Mutex<Instant>),
    Planner(&'a crate::browser::WebSession),
    Disabled,
}

pub(crate) struct CodexOutput {
    pub data: Vec<u8>,
    pub capture: Option<crate::browser::CapturedAnalysis>,
}

impl Codex {
    pub const DEFAULT_MODEL: &str = "gpt-6.2-sol";

    pub fn plan_script(
        browser: gennie_browser::Controller,
        settings: &gennie_llm::Settings,
        objective: &str,
        origin: Option<&str>,
        cancelled: &AtomicBool,
        activity: &ActivityLog,
    ) -> crate::Result<gennie_ca2web::BossPlan> {
        const PLAN_ATTEMPTS: usize = 3;
        let mut codex = Self::new(settings.model.clone(), Browser::from_controller(browser))?;
        codex.effort = Some(settings.effort.clone());
        codex.browser.check_runtime()?;
        let name = requested_name(objective).map(str::to_owned);
        let accepted = Arc::new(std::sync::Mutex::new(None));
        let (web, evidence) = codex.browser.serve_planner(activity, origin, |evidence| {
            let activity = activity.clone();
            let accepted = accepted.clone();
            let name=name.clone();
            Ok(gennie_mcp::ContextTool {
                definition: serde_json::json!({
                    "name":"ca2web_check_plan",
                    "description":"Comprueba el plan antes de terminar. Si es rechazado, revisa la aplicación y vuelve a comprobarlo en esta sesión.",
                    "inputSchema":serde_json::from_str::<serde_json::Value>(BOSS_PLAN_SCHEMA)?
                }),
                call: Box::new(move |payload, context| {
                    context.check()?;
                    let evidence = evidence.lock().map_err(|_| "Estado del plan inválido")?;
                    let candidate = validate_boss_plan(&serde_json::to_vec(&payload)?, &evidence, name.as_deref());
                    match candidate {
                        Ok(plan) => {
                            if plan.status == gennie_ca2web::Status::Ready {
                                *accepted.lock().map_err(|_| "Estado del plan inválido")? = Some(plan);
                            }
                            Ok(serde_json::json!({"accepted":true}))
                        }
                        Err(error) => {
                            activity.operational("Ca2Web Boss", format!("Corrigiendo el plan · {error}"));
                            Ok(serde_json::json!({
                                "accepted":false,"reason":error.to_string(),
                                "observations":evidence.observation_ids().collect::<Vec<_>>()
                            }))
                        }
                    }
                }),
            })
        })?;
        let prompt = format!(
            "{}\n\n{}\n\nOrigen indicado: {}\n\nSolicitud:\n{}",
            settings.agent_instructions(),
            gennie_ca2web::BOSS_INSTRUCTIONS,
            origin.unwrap_or("Identifica la interfaz oficial de la solicitud"),
            objective
        );
        let start = Instant::now();
        let mut correction = String::new();
        for attempt in 1..=PLAN_ATTEMPTS {
            let outcome: crate::Result<_> = (|| {
                let output = codex.invoke(
                    BrowserMode::Planner(&web),
                    &format!("{prompt}{correction}"),
                    cancelled,
                    start,
                    activity,
                )?;
                activity.operational("Ca2Web Boss", "Validando el plan antes de delegar");
                let evidence = evidence.lock().map_err(|_| "Estado del plan inválido")?;
                validate_boss_plan(&output.data, &evidence, name.as_deref())
            })();
            match outcome {
                Ok(plan) => {
                    if plan.status == gennie_ca2web::Status::Blocked {
                        activity.operational(
                            "Ca2Web Boss",
                            "El plan informó un impedimento antes de delegar",
                        );
                    }
                    return Ok(plan);
                }
                Err(error) => {
                    activity.operational(
                        "Ca2Web Boss",
                        format!("Planificación {attempt} de {PLAN_ATTEMPTS} · {error}"),
                    );
                    if cancelled.load(Ordering::Relaxed) {
                        return Err(error);
                    }
                    if let Some(plan) = accepted
                        .lock()
                        .map_err(|_| "Estado del plan inválido")?
                        .take()
                    {
                        activity.operational(
                            "Ca2Web Boss",
                            "Se recuperó el plan que ya estaba vinculado a un origen observado",
                        );
                        return Ok(plan);
                    }
                    if attempt == PLAN_ATTEMPTS || start.elapsed() >= TIME_LIMIT {
                        return Err(error);
                    }
                    let evidence = evidence.lock().map_err(|_| "Estado del plan inválido")?;
                    correction = format!(
                        "\n\nCorrige el plan anterior. Motivo: {error}\nObservaciones disponibles (identificador y origen): {}\nLas pestañas de exploración siguen disponibles. Comprueba la pestaña que contiene la aplicación y valida el plan con ca2web_check_plan antes de cerrar.",
                        serde_json::to_string(&evidence.observation_ids().collect::<Vec<_>>())?,
                    );
                    activity.operational(
                        "Ca2Web Boss",
                        format!("Reintentando la planificación con las mismas pestañas · intento {} de {PLAN_ATTEMPTS}", attempt + 1),
                    );
                }
            }
        }
        Err("Se agotaron los intentos de planificación".into())
    }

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
        Ok(Self {
            model,
            browser,
            effort: None,
            delegation: None,
        })
    }

    pub fn generate_script(
        browser: gennie_browser::Controller,
        settings: &gennie_llm::Settings,
        objective: &str,
        cancelled: Arc<AtomicBool>,
        activity: &ActivityLog,
    ) -> crate::Result<(Option<gennie_browser::routines::Bundle>, serde_json::Value)> {
        let mut codex = Self::new(settings.model.clone(), Browser::from_controller(browser))?;
        codex.generate_with_settings(settings, objective, cancelled, activity)
    }

    pub fn generate_delegated_script(
        browser: gennie_browser::Controller,
        settings: &gennie_llm::Settings,
        (origin, name, objective): (&str, &str, &str),
        cancelled: Arc<AtomicBool>,
        activity: &ActivityLog,
    ) -> crate::Result<(Option<gennie_browser::routines::Bundle>, serde_json::Value)> {
        let mut codex = Self::new(settings.model.clone(), Browser::from_controller(browser))?;
        codex.delegation = Some((origin.to_owned(), name.to_owned()));
        codex.generate_with_settings(settings, objective, cancelled, activity)
    }

    pub(crate) fn delegation(&self) -> Option<(&str, &str)> {
        self.delegation
            .as_ref()
            .map(|(origin, name)| (origin.as_str(), name.as_str()))
    }

    fn generate_with_settings(
        &mut self,
        settings: &gennie_llm::Settings,
        objective: &str,
        cancelled: Arc<AtomicBool>,
        activity: &ActivityLog,
    ) -> crate::Result<(Option<gennie_browser::routines::Bundle>, serde_json::Value)> {
        self.effort = Some(settings.effort.clone());
        let common = format!(
            "{}\n\n{}\n\n{}",
            bundle::INSTRUCTIONS.trim_end(),
            crate::runner::BROWSER_API.trim_end(),
            settings.agent_instructions()
        );
        let generation = crate::ca2web::generate(self, &common, objective, cancelled, activity);
        let analysis = gennie_ca2web::decode(&generation.outcome.map_err(|message| {
            let kind = if message == TIMEOUT_MESSAGE || message == TRIAL_TIMEOUT {
                io::ErrorKind::TimedOut
            } else {
                io::ErrorKind::Other
            };
            io::Error::new(kind, message)
        })?)?;
        let review = generation.ca2web.ok_or("Ca2Web no devolvió un resultado")?;
        activity.detail("Codex", "Resumen de la construcción", &analysis.analysis);
        let bundle = review
            .artifact
            .map(|artifact| artifact.script_bundle())
            .transpose()?;
        if let Some(bundle) = &bundle {
            activity.observe(
                "Ca2Web",
                &format!("Título del plugin propuesto · {}", bundle.name),
            );
        }
        activity.detail(
            "Ca2Web",
            "Resultado de la comprobación",
            &review.check.detail,
        );
        Ok((
            bundle,
            serde_json::json!({
                "analysis": analysis, "check": review.check, "trials":review.trials,
                "interaction_attempted":review.interaction_attempted,
                "monitoring_replayed":review.monitoring_replayed,
                "duration_ms": generation.duration_ms, "model":generation.model,
            }),
        ))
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
        activity.operational("Banco", "Preparando Codex independiente y el navegador");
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
        mode: BrowserMode<'_>,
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
        let progress = match &mode {
            BrowserMode::Analysis(_, clock) => Some(*clock),
            _ => None,
        };
        if expired(start, progress) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                if progress.is_some() {
                    TRIAL_TIMEOUT
                } else {
                    TIMEOUT_MESSAGE
                },
            ));
        }
        let exploration = matches!(&mode, BrowserMode::Exploration);
        let output_schema = match &mode {
            BrowserMode::Planner(_) => Some(BOSS_PLAN_SCHEMA),
            BrowserMode::Analysis(..) => Some(DELIVERY_SCHEMA),
            BrowserMode::Disabled => Some(CHECK_SCHEMA),
            BrowserMode::Exploration => None,
        };
        let owned_web;
        let web = match mode {
            BrowserMode::Disabled => None,
            BrowserMode::Planner(web) => Some(web),
            BrowserMode::Analysis(web, _) => {
                owned_web = web;
                Some(&owned_web)
            }
            BrowserMode::Exploration => {
                self.browser
                    .check_runtime()
                    .map_err(|error| io::Error::other(error.to_string()))?;
                owned_web = self.browser.serve(activity).map_err(|_| {
                    io::Error::other("No se pudo iniciar el MCP de navegador del banco")
                })?;
                Some(&owned_web)
            }
        };
        if web.is_some() {
            activity.operational("Banco", "Preparó el MCP lab_browser");
        }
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
        if let Some(effort) = &self.effort {
            child.args([
                "-c",
                &format!(
                    "model_reasoning_effort={}",
                    serde_json::to_string(effort).map_err(io::Error::other)?
                ),
            ]);
        }
        if let Some(format) = output_schema {
            let schema = scratch.0.join("output-schema.json");
            fs::write(&schema, format)
                .map_err(|_| io::Error::other("No se pudo preparar el formato de respuesta"))?;
            child.arg("--output-schema").arg(schema);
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
        let result = wait_for_exit(&mut child, cancelled, start, progress);
        drop(child);
        reader
            .join()
            .map_err(|_| io::Error::other("Falló el lector de actividad de Codex"))?;
        result?;
        let capture = web.and_then(crate::browser::WebSession::captured_analysis);
        if exploration {
            activity.operational("Banco", "Recibiendo el manifiesto del candidato");
        }
        let mut data = Vec::new();
        if let Ok(file) = File::open(output) {
            file.take(bundle::OUTPUT_LIMIT as u64 + 1)
                .read_to_end(&mut data)?;
        }
        Ok(CodexOutput { data, capture })
    }
}

pub(crate) fn validate_boss_plan(
    bytes: &[u8],
    evidence: &crate::browser::PlanningEvidence,
    name: Option<&str>,
) -> crate::Result<gennie_ca2web::BossPlan> {
    let mut draft: serde_json::Map<String, serde_json::Value> =
        serde_json::from_slice(bytes).map_err(|_| "Ca2Web Boss no devolvió un plan válido")?;
    let id = draft
        .remove("observation_id")
        .ok_or("Falta la observación de la página en el plan")?;
    if draft.contains_key("origin") {
        return Err("Indica la observación del navegador en vez de escribir la dirección".into());
    }
    let origin = if id.is_null() {
        if draft.get("status").and_then(serde_json::Value::as_str) == Some("ready") {
            return Err("Elige una observación de la pestaña que muestra la aplicación".into());
        }
        None
    } else {
        let origin = id
            .as_u64()
            .and_then(|id| usize::try_from(id).ok())
            .and_then(|id| evidence.observed_origin(id))
            .ok_or("La observación indicada no pertenece a este intento del navegador")?;
        Some(origin)
    };
    draft.insert("origin".into(), serde_json::json!(origin));
    let mut plan = gennie_ca2web::BossPlan::decode(&serde_json::to_vec(&draft)?)?;
    if let (Some(name), [function]) = (name, plan.functions.as_mut_slice()) {
        function.name = name.to_owned();
    }
    Ok(plan)
}

fn expired(start: Instant, progress: Option<&std::sync::Mutex<Instant>>) -> bool {
    let last = progress
        .and_then(|clock| clock.lock().ok().map(|time| *time))
        .unwrap_or(start);
    last.max(start).elapsed() >= TIME_LIMIT
}

#[test]
fn active_trial_at_minute_five_keeps_its_delivery_window() {
    let start = Instant::now() - Duration::from_secs(301);
    let progress = std::sync::Mutex::new(start + Duration::from_secs(277));
    assert!(!expired(start, Some(&progress)));
    assert!(expired(start, None));
    assert!(expired(start, Some(&std::sync::Mutex::new(start))));
}

fn wait_for_exit(
    child: &mut OwnedChild,
    cancelled: &AtomicBool,
    start: Instant,
    progress: Option<&std::sync::Mutex<Instant>>,
) -> io::Result<()> {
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
        if expired(start, progress) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                if progress.is_some() {
                    TRIAL_TIMEOUT
                } else {
                    TIMEOUT_MESSAGE
                },
            ));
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
