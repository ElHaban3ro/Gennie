//! Rutas de la Mini App bajo el mismo listener de loopback del dashboard.
use super::Server;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{Method, StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use gennie_backend::api::{TelegramVoiceAction, TelegramVoiceError, TelegramVoiceRelay};
use serde_json::json;
use std::{convert::Infallible, sync::Arc, time::Duration};

const PEER: &str = "/voice/peer";
const INDEX: &[u8] = include_bytes!("../../../telegram/mini-app/index.html");
const ASSETS: [(&str, &str, &[u8]); 3] = [
    (
        "/voice/voice.mjs",
        "text/javascript; charset=utf-8",
        include_bytes!("../../../telegram/mini-app/voice.mjs"),
    ),
    (
        "/voice/voice.css",
        "text/css; charset=utf-8",
        include_bytes!("../../../telegram/mini-app/voice.css"),
    ),
    (
        "/voice/gennie.png",
        "image/png",
        include_bytes!("../../../telegram/mini-app/gennie.png"),
    ),
];
pub(super) const POLICY: &str = "default-src 'none'; script-src 'self' https://telegram.org; style-src 'self'; img-src 'self'; connect-src 'self'; media-src 'self' blob:; base-uri 'none'; form-action 'none'";

pub(super) async fn clean_sessions(relay: Option<Arc<TelegramVoiceRelay>>) -> Infallible {
    let Some(relay) = relay else {
        return std::future::pending().await;
    };
    let mut timer = tokio::time::interval(Duration::from_secs(2));
    loop {
        timer.tick().await;
        relay.cleanup();
    }
}

pub(super) fn routes() -> Router<Server> {
    let mut router = Router::new()
        .route("/voice", get(with_slash))
        .route("/voice/", get(asset))
        .route(PEER, post(peer).layer(DefaultBodyLimit::max(285_000)));
    for (path, _, _) in ASSETS {
        router = router.route(path, get(asset));
    }
    router
}

pub(super) fn is_route(method: &Method, path: &str) -> bool {
    match *method {
        Method::GET | Method::HEAD => path == "/voice" || resource(path).is_some(),
        Method::POST => path == PEER,
        _ => false,
    }
}

async fn with_slash(uri: Uri) -> Redirect {
    let target = match uri.query() {
        Some(query) => format!("/voice/?{query}"),
        None => "/voice/".to_owned(),
    };
    Redirect::temporary(&target)
}

fn resource(path: &str) -> Option<(&'static str, &'static [u8])> {
    if path == "/voice/" {
        return Some(("text/html; charset=utf-8", INDEX));
    }
    ASSETS
        .iter()
        .find(|(name, _, _)| *name == path)
        .map(|(_, mime, bytes)| (*mime, *bytes))
}

async fn asset(uri: Uri) -> Response {
    match resource(uri.path()) {
        Some((mime, bytes)) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn peer(State(state): State<Server>, Json(action): Json<TelegramVoiceAction>) -> Response {
    let result = state
        .voice_relay
        .ok_or(TelegramVoiceError::Unavailable)
        .and_then(|relay| relay.peer(action));
    match result {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => {
            let status = match error {
                TelegramVoiceError::Invalid => StatusCode::BAD_REQUEST,
                TelegramVoiceError::Unauthorized => StatusCode::UNAUTHORIZED,
                TelegramVoiceError::Forbidden => StatusCode::FORBIDDEN,
                TelegramVoiceError::Missing => StatusCode::NOT_FOUND,
                TelegramVoiceError::Conflict => StatusCode::CONFLICT,
                TelegramVoiceError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
            };
            (status, Json(json!({}))).into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dashboard::{access::Access, router};
    use gennie_db::Database;
    use std::path::Path;
    use tokio::{net::TcpListener, sync::mpsc};

    #[tokio::test]
    async fn voice_uses_the_dashboard_listener_and_preserves_http_access_boundaries() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let authority = listener.local_addr().unwrap().to_string();
        let origin = format!("http://{authority}");
        let auth =
            gennie_auth::Auth::open(Database::open(Path::new(":memory:"), 500).unwrap()).unwrap();
        let (commands, mut command_queue) = mpsc::channel(1);
        let (history, _) = mpsc::channel(1);
        let app = router(Server {
            authority,
            origin: origin.clone(),
            access: Access::new(true).unwrap(),
            auth,
            voice_relay: Some(Arc::new(TelegramVoiceRelay::default())),
            auth_work: Arc::new(tokio::sync::Semaphore::new(2)),
            script_work: Arc::new(tokio::sync::Semaphore::new(1)),
            commands,
            history,
        });
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let alias = client
            .get(format!("{origin}/voice?session=fixture"))
            .send()
            .await
            .unwrap();
        assert_eq!(alias.status(), StatusCode::TEMPORARY_REDIRECT);
        assert_eq!(alias.headers()[header::LOCATION], "/voice/?session=fixture");
        let page = client.get(format!("{origin}/voice/")).send().await.unwrap();
        assert_eq!(page.status(), StatusCode::OK);
        assert_eq!(page.headers()[header::CONTENT_SECURITY_POLICY], POLICY);
        assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
        assert!(
            page.text()
                .await
                .unwrap()
                .contains("<title>Llamada de voz · Gennie</title>")
        );
        for (path, mime, bytes) in ASSETS {
            let response = client.get(format!("{origin}{path}")).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()[header::CONTENT_TYPE], mime);
            assert_eq!(response.bytes().await.unwrap().as_ref(), bytes);
        }

        let offer = json!({"action":"menu-offer","initData":"fake","sdp":"v=0\nm=audio 9 UDP/TLS/RTP/SAVPF 111"});
        let post = |path: &str, request_origin: &str, body: String| {
            client
                .post(format!("{origin}{path}"))
                .header(header::ORIGIN, request_origin)
                .header(header::CONTENT_TYPE, "application/json")
                .body(body)
        };
        assert_eq!(
            post(PEER, &origin, offer.to_string())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            post(PEER, "https://foreign.example", offer.to_string())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            post(PEER, &origin, offer.to_string())
                .header(header::HOST, "foreign.example")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::MISDIRECTED_REQUEST
        );
        assert_eq!(
            post(PEER, &origin, "x".repeat(285_001))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
        assert_eq!(
            post(
                PEER,
                &origin,
                json!({"action":"create","bot":123,"user":456}).to_string()
            )
            .send()
            .await
            .unwrap()
            .status(),
            StatusCode::UNPROCESSABLE_ENTITY
        );
        for path in ["/api/host", "/voice/host", "/api/command"] {
            let response = post(path, &origin, "{}".into()).send().await.unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
            assert_eq!(
                response.headers()[header::CONTENT_SECURITY_POLICY],
                super::super::POLICY
            );
        }
        assert!(command_queue.try_recv().is_err());
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
    }
}
