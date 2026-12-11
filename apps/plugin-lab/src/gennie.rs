use crate::{ActivityLog, Browser, Generation, Method, Result, bundle, codex::Scratch};
use gennie_llm::{
    Settings,
    codex::builder::{BuilderControl, BuilderSession},
};
use gennie_mcp::{ContextTool, Tool};
use serde_json::{Value, json};
use std::{
    env,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

const INSTRUCTIONS: &str = include_str!("gennie-instructions.txt");
const TIMEOUT: Duration = Duration::from_secs(300);

pub(crate) fn generate(
    browser: &Browser,
    model: &str,
    common: &str,
    request: &str,
    cancelled: &AtomicBool,
    activity: &ActivityLog,
) -> Generation {
    let start = Instant::now();
    let instructions = format!("{common}\n\n{}", INSTRUCTIONS.trim_end());
    let outcome = build(
        browser,
        model,
        &instructions,
        request,
        cancelled,
        activity,
        start,
    )
    .map_err(|error| error.to_string());
    Generation {
        ca2web: None,
        method: Method::Gennie,
        model: model.into(),
        duration_ms: i64::try_from(start.elapsed().as_millis()).unwrap_or(i64::MAX),
        full_prompt: format!("{instructions}\n\nSolicitud:\n{request}"),
        outcome,
    }
}

fn build(
    browser: &Browser,
    model: &str,
    instructions: &str,
    request: &str,
    cancelled: &AtomicBool,
    activity: &ActivityLog,
    start: Instant,
) -> Result<Vec<u8>> {
    if cancelled.load(Ordering::Acquire) {
        return Err("Cancelado".into());
    }
    browser.check_runtime()?;
    let settings = Settings {
        model: model.into(),
        read_files: false,
        write_files: false,
        run_commands: false,
        local_actions: false,
        ..Settings::default()
    };
    settings.validate()?;
    let binary = env::var_os("PATH")
        .and_then(|path| {
            env::split_paths(&path)
                .map(|dir| dir.join("codex"))
                .find(|path| path.is_file())
        })
        .ok_or("Codex CLI no está en PATH")?;
    let scratch = Scratch::new()?;
    let output = Arc::new(Mutex::new(None));
    let web = browser.serve_with_tools(
        activity,
        [submission(output.clone()), progress(activity.clone())],
    )?;
    let control = BuilderControl::default().with_binary(binary);
    activity.record("Gennie", "Abriendo una sesión aislada del Constructor");
    let stop = thread::scope(|scope| {
        let (done, stop) = mpsc::channel::<()>();
        let cancellation = control.clone();
        let watcher = scope.spawn(move || {
            loop {
                if cancelled.load(Ordering::Acquire) || start.elapsed() >= TIMEOUT {
                    cancellation.cancel();
                    break;
                }
                if !matches!(
                    stop.recv_timeout(Duration::from_millis(100)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    break;
                }
            }
        });
        let result = (|| -> Result<Vec<u8>> {
            let mut session = BuilderSession::connect(
                scratch.0.clone(),
                &settings,
                web.launch(),
                instructions.to_owned(),
                None,
                control,
            )?;
            session.set_goal(
                "Construye las funciones reutilizables solicitadas y entrega el JSON del banco.",
            )?;
            session.turn(request)?;
            if output
                .lock()
                .map_err(|_| "No se pudo leer la entrega")?
                .is_none()
            {
                activity.record("Gennie", "Revisando el resultado pendiente");
                session.turn("Revisa el trabajo anterior y entrega el bundle con lab_submit si puedes completarlo.")?;
            }
            let data = output.lock().map_err(|_| "No se pudo leer la entrega")?.take()
                .ok_or("El Constructor terminó sin entregar el JSON del banco. Revisa la actividad y el acceso al sitio.")?;
            Ok(data)
        })();
        let _ = done.send(());
        let _ = watcher.join();
        result
    });
    if cancelled.load(Ordering::Acquire) {
        return Err("Cancelado".into());
    }
    if start.elapsed() >= TIMEOUT {
        return Err("El Constructor alcanzó el límite de tiempo del banco".into());
    }
    stop
}

fn submission(output: Arc<Mutex<Option<Vec<u8>>>>) -> ContextTool {
    Tool {
        definition: json!({
            "name":"lab_submit",
            "description":"Entrega al banco el manifiesto lab-js-v1 con el código JavaScript de cada función. Valida su estructura y no ejecuta la rutina.",
            "inputSchema":{"type":"object","properties":{"bundle":{"type":"object"}},"required":["bundle"],"additionalProperties":false}
        }),
        call: Box::new(move |args: Value| {
            let data = serde_json::to_vec(args.get("bundle").ok_or("Falta el objeto bundle")?)?;
            bundle::decode(&data)?;
            *output.lock().map_err(|_| "No se pudo aceptar la entrega")? = Some(data);
            Ok(json!({"status":"accepted"}))
        }),
    }.into()
}

fn progress(activity: ActivityLog) -> ContextTool {
    Tool {
        definition: json!({
            "name":"lab_progress",
            "description":"Comunica un hallazgo o impedimento breve. El mensaje se muestra durante esta ejecución.",
            "inputSchema":{"type":"object","properties":{"message":{"type":"string","maxLength":400}},"required":["message"],"additionalProperties":false}
        }),
        call: Box::new(move |args: Value| {
            let message = args["message"].as_str().map(str::trim).filter(|text| !text.is_empty() && text.chars().count() <= 400)
                .ok_or("Escribe un avance de hasta 400 caracteres")?;
            activity.report("Gennie", message.into());
            Ok(json!({"status":"reported"}))
        }),
    }.into()
}
