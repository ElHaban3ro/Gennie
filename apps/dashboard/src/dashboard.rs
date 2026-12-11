mod access;
mod auth;
mod bridge;
mod logos;
mod voice;

use access::Access;
use axum::{
    Extension, Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Request, State},
    http::{StatusCode, Uri, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use gennie_backend::api;
use serde_json::{Value, json};
use std::{net::Ipv4Addr, time::Duration};
use tokio::{
    net::TcpListener,
    sync::{mpsc, oneshot},
};

const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
const MAX_REQUEST_BYTES: usize = 7 * 1024 * 1024;

struct Work {
    command: bridge::Command,
    reply: oneshot::Sender<Result<Value, String>>,
}

#[derive(Clone)]
struct Server {
    authority: String,
    origin: String,
    access: Access,
    auth: gennie_auth::Auth,
    voice_relay: Option<std::sync::Arc<api::TelegramVoiceRelay>>,
    auth_work: std::sync::Arc<tokio::sync::Semaphore>,
    script_work: std::sync::Arc<tokio::sync::Semaphore>,
    commands: mpsc::Sender<Option<Work>>,
    history: mpsc::Sender<Option<Work>>,
}

pub(super) fn run(port: u16, require_token: bool) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(serve(port, Access::new(require_token)?))
}

async fn serve(port: u16, access: Access) -> Result<(), String> {
    #[cfg(unix)]
    let stop = {
        use tokio::signal::unix::{SignalKind, signal};
        let mut interrupt = signal(SignalKind::interrupt()).map_err(|error| error.to_string())?;
        let mut terminate = signal(SignalKind::terminate()).map_err(|error| error.to_string())?;
        async move {
            tokio::select! {
                _ = interrupt.recv() => Ok(()),
                _ = terminate.recv() => Ok(()),
            }
        }
    };
    #[cfg(not(unix))]
    let stop = async {
        tokio::signal::ctrl_c()
            .await
            .map_err(|error| error.to_string())
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|error| format!("No se pudo abrir el puerto web local {port}: {error}"))?;
    let authority = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .to_string();
    let origin = format!("http://{authority}");
    let (commands, mut queue) = mpsc::channel::<Option<Work>>(8);
    let (ready, startup) = oneshot::channel();
    let worker = tokio::task::spawn_blocking(move || {
        let start = bridge::initialize();
        let started = start.is_ok();
        let received = ready.send(start).is_ok();
        if started {
            if received {
                while let Some(Some(work)) = queue.blocking_recv() {
                    let _ = work.reply.send(bridge::dispatch(work.command));
                }
            }
            api::shutdown()?;
        }
        Ok::<_, String>(())
    });
    let (auth, voice_relay) = startup
        .await
        .map_err(|_| "El coordinador no pudo arrancar")??;
    let (history, mut reads) = mpsc::channel::<Option<Work>>(8);
    let history_worker = tokio::task::spawn_blocking(move || {
        while let Some(Some(work)) = reads.blocking_recv() {
            if !work.reply.is_closed() {
                let _ = work.reply.send(bridge::dispatch(work.command));
            }
        }
    });
    eprintln!("Abre Gennie en {}", access.location(&origin));
    let state = Server {
        authority,
        origin,
        access,
        auth,
        voice_relay: voice_relay.clone(),
        auth_work: std::sync::Arc::new(tokio::sync::Semaphore::new(2)),
        script_work: std::sync::Arc::new(tokio::sync::Semaphore::new(1)),
        commands: commands.clone(),
        history: history.clone(),
    };
    let router = router(state);
    // Al cerrar el listener se drenan las lecturas antes de que el worker cierre SQLite.
    let result = tokio::select! {
        result = async { axum::serve(listener, router).await } => result.map_err(|error| error.to_string()),
        result = stop => result,
        result = voice::clean_sessions(voice_relay) => match result {},
    };
    let _ = history.send(None).await;
    let history_result = history_worker.await;
    let _ = commands.send(None).await;
    worker
        .await
        .map_err(|_| "El worker web terminó inesperadamente")??;
    history_result.map_err(|_| "El lector web del historial terminó inesperadamente")?;
    result
}

fn router(state: Server) -> Router {
    Router::new()
        .merge(auth::routes())
        .merge(voice::routes())
        .route(
            "/api/command",
            post(command).layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES)),
        )
        .fallback(get(asset_response))
        .layer(middleware::from_fn_with_state(state.clone(), local_request))
        .with_state(state)
}

async fn local_request(State(state): State<Server>, mut request: Request, next: Next) -> Response {
    let policy = if voice::is_route(request.method(), request.uri().path()) {
        voice::POLICY
    } else {
        POLICY
    };
    let mut response = match auth::check_request(
        &state,
        request.method(),
        request.uri().path(),
        request.headers(),
    )
    .await
    {
        Ok(session) => {
            if let Some(session) = session {
                request.extensions_mut().insert(session);
            }
            next.run(request).await
        }
        Err(response) => response,
    };
    for (name, value) in [
        ("content-security-policy", policy),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("cache-control", "no-store"),
    ] {
        response
            .headers_mut()
            .insert(name, value.parse().expect("Cabecera fija"));
    }
    response
}

async fn command(
    State(state): State<Server>,
    Extension(session): Extension<gennie_auth::Session>,
    body: Bytes,
) -> Response {
    let Ok(command) = serde_json::from_slice(&body) else {
        return error(StatusCode::BAD_REQUEST, "La operación web no es válida.");
    };
    if matches!(&command, bridge::Command::BrowserDebug { .. }) && !session.account.is_admin {
        return error(
            StatusCode::FORBIDDEN,
            "El diagnóstico del navegador requiere una cuenta de administrador.",
        );
    }
    if let bridge::Command::SourceLogo { source } = command {
        return Json(json!({"data": logos::resolve(source).await})).into_response();
    }
    if matches!(command, bridge::Command::Snapshot) {
        return match bridge::dispatch(command) {
            Ok(data) => Json(json!({"data": data})).into_response(),
            Err(message) => error(StatusCode::SERVICE_UNAVAILABLE, &message),
        };
    }
    if matches!(
        &command,
        bridge::Command::PluginChange {
            change: bridge::PluginChange::ScriptRun { .. }
                | bridge::PluginChange::ScriptGenerate { .. }
                | bridge::PluginChange::ScriptGenerateBoss { .. }
        }
    ) {
        let Ok(permit) = state.script_work.clone().try_acquire_owned() else {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                "Ya hay una operación JavaScript en curso.",
            );
        };
        return match tokio::task::spawn_blocking(move || {
            let _permit = permit;
            bridge::dispatch(command)
        })
        .await
        {
            Ok(Ok(data)) => Json(json!({"data":data})).into_response(),
            Ok(Err(message)) => error(StatusCode::UNPROCESSABLE_ENTITY, &message),
            Err(_) => error(
                StatusCode::SERVICE_UNAVAILABLE,
                "La operación JavaScript se interrumpió.",
            ),
        };
    }
    let (reply, response) = oneshot::channel();
    let queue = if matches!(command, bridge::Command::History { .. }) {
        &state.history
    } else {
        &state.commands
    };
    if queue.try_send(Some(Work { command, reply })).is_err() {
        return error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Gennie está ocupado o se está cerrando.",
        );
    }
    match tokio::time::timeout(Duration::from_secs(45), response).await {
        Ok(Ok(Ok(data))) => Json(json!({"data": data})).into_response(),
        Ok(Ok(Err(message))) => error(StatusCode::UNPROCESSABLE_ENTITY, &message),
        Ok(Err(_)) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "El coordinador de Gennie se cerró.",
        ),
        Err(_) => error(
            StatusCode::GATEWAY_TIMEOUT,
            "Verifica el resultado antes de repetir la operación.",
        ),
    }
}

fn error(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"error": message}))).into_response()
}

async fn asset_response(State(state): State<Server>, uri: Uri) -> Response {
    let path = match uri.path() {
        "/" => "index.html",
        path => path.trim_start_matches('/'),
    };
    let Some(asset) = embedded_asset(path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let content_type = match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        _ => "application/octet-stream",
    };
    let body = if path == "index.html" {
        state.access.prepare_index(asset)
    } else {
        Body::from(asset)
    };
    ([(header::CONTENT_TYPE, content_type)], body).into_response()
}

fn embedded_asset(path: &str) -> Option<&'static [u8]> {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"))
}
