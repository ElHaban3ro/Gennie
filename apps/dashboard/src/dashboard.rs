mod bridge;

use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    platform::run_return::EventLoopExtRunReturn,
    window::WindowBuilder,
};
use wry::{NewWindowResponse, WebViewBuilder, http::Response};

use bridge::{Reply, Request};

#[cfg(windows)]
const ORIGIN: &str = "http://gennie.localhost";
#[cfg(not(windows))]
const ORIGIN: &str = "gennie://localhost";

const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; base-uri 'none'; form-action 'none'";
const MAX_REQUEST_BYTES: usize = 128 * 1024;

pub(super) fn run() -> Result<(), String> {
    let mut events = EventLoopBuilder::<Reply>::with_user_event().build();
    let window = WindowBuilder::new()
        .with_title("Gennie")
        .with_inner_size(LogicalSize::new(1272, 850))
        .with_min_inner_size(LogicalSize::new(700, 540))
        .build(&events)
        .map_err(|error| error.to_string())?;
    let (sender, receiver) = mpsc::sync_channel::<Request>(4);
    let ipc_sender = sender.clone();
    let rejected = events.create_proxy();
    let webview = WebViewBuilder::new()
        .with_url(format!("{ORIGIN}/"))
        .with_devtools(false)
        .with_custom_protocol("gennie".into(), |_, request| {
            asset_response(request.uri().path())
        })
        .with_navigation_handler(|url| url == format!("{ORIGIN}/"))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |message| {
            if message.body().len() > MAX_REQUEST_BYTES || !local_document(message.uri()) {
                return;
            }
            if let Ok(request) = serde_json::from_str::<Request>(message.body())
                && let Err(error) = ipc_sender.try_send(request)
            {
                let request = match error {
                    TrySendError::Full(request) | TrySendError::Disconnected(request) => request,
                };
                let _ = rejected.send_event(Reply::new(
                    request.id,
                    Err("El dashboard está ocupado o se está cerrando".into()),
                ));
            }
        });

    #[cfg(target_os = "linux")]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        webview.build_gtk(
            window
                .default_vbox()
                .ok_or("La ventana de Gennie no tiene un contenedor")?,
        )
    };
    #[cfg(not(target_os = "linux"))]
    let webview = webview.build(&window);
    let webview = webview.map_err(|error| error.to_string())?;

    #[cfg(unix)]
    let signal = Arc::new(AtomicBool::new(false));
    #[cfg(unix)]
    let signal_id = signal_hook::flag::register(signal_hook::consts::SIGINT, signal.clone())
        .map_err(|error| error.to_string())?;

    let updates = events.create_proxy();
    let closing = Arc::new(AtomicBool::new(false));
    let worker_closing = closing.clone();
    let worker = thread::Builder::new()
        .name("gennie-dashboard".into())
        .spawn(move || bridge::serve(receiver, updates, worker_closing));
    let worker = match worker {
        Ok(worker) => worker,
        Err(error) => {
            #[cfg(unix)]
            signal_hook::low_level::unregister(signal_id);
            return Err(error.to_string());
        }
    };

    let code = events.run_return(|event, _, control| {
        *control = ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(200));

        #[cfg(unix)]
        if signal.load(Ordering::Relaxed) {
            *control = ControlFlow::Exit;
            return;
        }

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control = ControlFlow::Exit;
            }
            Event::UserEvent(reply) => {
                if let Ok(data) = serde_json::to_string(&reply)
                    && let Ok(argument) = serde_json::to_string(&data)
                    && webview
                        .evaluate_script(&format!("window.gennieReceive?.(JSON.parse({argument}))"))
                        .is_err()
                {
                    eprintln!(
                        "event=dashboard_reply_failed module=dashboard version={}",
                        env!("CARGO_PKG_VERSION")
                    );
                }
            }
            _ => {}
        }
    });

    closing.store(true, Ordering::Relaxed);
    drop(webview);
    drop(window);
    drop(sender);
    let shutdown = worker
        .join()
        .map_err(|_| "El worker del dashboard terminó inesperadamente")?;
    #[cfg(unix)]
    signal_hook::low_level::unregister(signal_id);
    shutdown?;
    if code == 0 {
        Ok(())
    } else {
        Err(format!("La ventana de Gennie se cerró con código {code}"))
    }
}

fn local_document(uri: &wry::http::Uri) -> bool {
    uri.path() == "/"
        && uri.query().is_none()
        && uri.scheme_str() == ORIGIN.split_once("://").map(|(scheme, _)| scheme)
        && uri.host() == ORIGIN.split_once("://").map(|(_, host)| host)
        && uri.port().is_none()
}

fn asset_response(path: &str) -> Response<Cow<'static, [u8]>> {
    let path = if path == "/" {
        "index.html"
    } else {
        path.trim_start_matches('/')
    };
    let asset: Option<&'static [u8]> = include!(concat!(env!("OUT_DIR"), "/assets.rs"));
    let Some(asset) = asset else {
        return Response::builder()
            .status(404)
            .body(Cow::Borrowed(&[][..]))
            .expect("Respuesta fija");
    };
    let content_type = match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        _ => "application/octet-stream",
    };
    Response::builder()
        .header("Content-Type", content_type)
        .header("Content-Security-Policy", POLICY)
        .header("X-Content-Type-Options", "nosniff")
        .body(Cow::Borrowed(asset))
        .expect("Cabeceras fijas")
}
