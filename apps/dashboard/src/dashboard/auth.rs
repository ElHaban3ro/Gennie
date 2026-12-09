use super::{Server, embedded_asset, error};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use gennie_auth::{Auth, Error, OpenSession, Session};
use serde::Deserialize;
use serde_json::json;

const LOGIN: &str = "/api/auth/login";
const SESSION: &str = "/api/auth/session";
const PASSWORD: &str = "/api/auth/password";
const PROFILE: &str = "/api/auth/profile";
const USERS: &str = "/api/auth/users";
const CREATE_USER: &str = "/api/auth/create-user";
const LOGOUT: &str = "/api/auth/logout";
const COOKIE: &str = "gennie_session";

pub(super) fn routes() -> Router<Server> {
    Router::new()
        .route(LOGIN, post(login))
        .route(SESSION, post(status))
        .route(PASSWORD, post(password))
        .route(LOGOUT, post(logout))
        .route(PROFILE, post(profile))
        .route(USERS, post(users))
        .route(CREATE_USER, post(create_user))
        .layer(DefaultBodyLimit::max(4096))
}

pub(super) async fn check_request(
    state: &Server,
    method: &Method,
    path: &str,
    headers: &HeaderMap,
) -> Result<Option<Session>, Response> {
    if headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        != Some(&state.authority)
    {
        return Err(StatusCode::MISDIRECTED_REQUEST.into_response());
    }
    let origin = headers.get(header::ORIGIN);
    let safe = matches!(*method, Method::GET | Method::HEAD);
    if (origin.is_some() || !safe)
        && origin.and_then(|value| value.to_str().ok()) != Some(state.origin.as_str())
    {
        return Err(error(
            StatusCode::FORBIDDEN,
            "La petición debe provenir del dashboard local.",
        ));
    }
    if super::voice::is_route(method, path)
        || (safe
            && (matches!(path, "/" | "/index.html")
                || (path.starts_with("/assets/") && embedded_asset(&path[1..]).is_some())))
    {
        return Ok(None);
    }
    state
        .access
        .authorize(headers)
        .map_err(|message| error(StatusCode::FORBIDDEN, message))?;

    let session = if method == Method::POST && path == LOGIN {
        None
    } else {
        let session = read_session(state, headers).await?;
        if session.must_change_password
            && !(method == Method::POST && matches!(path, SESSION | PASSWORD | LOGOUT))
        {
            return Err(error(
                StatusCode::FORBIDDEN,
                "Cambia la contraseña para abrir el dashboard.",
            ));
        }
        Some(session)
    };
    if method == Method::POST
        && headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            != Some("application/json")
    {
        return Err(error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "La petición debe ser JSON.",
        ));
    }
    Ok(session)
}

#[derive(Deserialize)]
struct Credentials {
    username: String,
    password: String,
}

#[derive(Deserialize)]
struct ChangePassword {
    current_password: String,
    new_password: String,
}

async fn login(State(state): State<Server>, Json(input): Json<Credentials>) -> Response {
    match credential_work(&state, move |auth| {
        auth.login(&input.username, &input.password)
    })
    .await
    {
        Ok(opened) => session_response(opened),
        Err(response) => response,
    }
}

async fn status(Extension(session): Extension<Session>) -> Response {
    session_data(session).into_response()
}

async fn password(
    State(state): State<Server>,
    headers: HeaderMap,
    Json(input): Json<ChangePassword>,
) -> Response {
    let Some(token) = cookie(&headers) else {
        return auth_error(Error::Unauthenticated);
    };
    let token = token.to_owned();
    match credential_work(&state, move |auth| {
        auth.change_password(&token, &input.current_password, &input.new_password)
    })
    .await
    {
        Ok(opened) => session_response(opened),
        Err(response) => response,
    }
}

#[derive(Deserialize)]
struct Profile {
    username: String,
    display_name: String,
}

#[derive(Deserialize)]
struct NewUser {
    #[serde(flatten)]
    profile: Profile,
    password: String,
}

async fn profile(
    State(state): State<Server>,
    headers: HeaderMap,
    Json(input): Json<Profile>,
) -> Response {
    let Some(token) = cookie(&headers).map(str::to_owned) else {
        return auth_error(Error::Unauthenticated);
    };
    let auth = state.auth.clone();
    match blocking(move || auth.update_profile(&token, &input.username, &input.display_name)).await
    {
        Ok(session) => session_data(session).into_response(),
        Err(response) => response,
    }
}

async fn users(State(state): State<Server>, headers: HeaderMap) -> Response {
    let Some(token) = cookie(&headers).map(str::to_owned) else {
        return auth_error(Error::Unauthenticated);
    };
    let auth = state.auth.clone();
    match blocking(move || auth.users(&token)).await {
        Ok(users) => {
            Json(json!({"data": users.into_iter().map(session_value).collect::<Vec<_>>()}))
                .into_response()
        }
        Err(response) => response,
    }
}

async fn create_user(
    State(state): State<Server>,
    headers: HeaderMap,
    Json(input): Json<NewUser>,
) -> Response {
    let Some(token) = cookie(&headers).map(str::to_owned) else {
        return auth_error(Error::Unauthenticated);
    };
    match credential_work(&state, move |auth| {
        auth.create_user(
            &token,
            &input.profile.username,
            &input.profile.display_name,
            &input.password,
        )
    })
    .await
    {
        Ok(user) => (StatusCode::CREATED, session_data(user)).into_response(),
        Err(response) => response,
    }
}

async fn logout(State(state): State<Server>, headers: HeaderMap) -> Response {
    let Some(token) = cookie(&headers) else {
        return auth_error(Error::Unauthenticated);
    };
    let auth = state.auth.clone();
    let token = token.to_owned();
    if let Err(response) = blocking(move || auth.logout(&token)).await {
        return response;
    }
    let mut response = Json(json!({"data": null})).into_response();
    set_cookie(&mut response, "", "; Max-Age=0");
    response
}

async fn credential_work<T: Send + 'static>(
    state: &Server,
    work: impl FnOnce(Auth) -> Result<T, Error> + Send + 'static,
) -> Result<T, Response> {
    let permit = state
        .auth_work
        .clone()
        .try_acquire_owned()
        .map_err(|_| auth_error(Error::TooManyAttempts))?;
    let auth = state.auth.clone();
    blocking(move || {
        let _permit = permit;
        work(auth)
    })
    .await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Response> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| auth_error(Error::Unavailable))?
        .map_err(auth_error)
}

async fn read_session(state: &Server, headers: &HeaderMap) -> Result<Session, Response> {
    let token = cookie(headers)
        .ok_or_else(|| auth_error(Error::Unauthenticated))?
        .to_owned();
    let auth = state.auth.clone();
    blocking(move || auth.session(&token)).await
}

fn cookie(headers: &HeaderMap) -> Option<&str> {
    let mut cookies = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|header| header.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .filter_map(|(name, value)| (name == COOKIE).then_some(value));
    let token = cookies.next()?;
    cookies.next().is_none().then_some(token)
}

fn session_response(opened: OpenSession) -> Response {
    let mut response = session_data(opened.session).into_response();
    set_cookie(&mut response, &opened.token, "");
    response
}

fn set_cookie(response: &mut Response, token: &str, options: &str) {
    // El servidor solo usa HTTP en 127.0.0.1. Safari anterior al soporte de
    // Secure en loopback descarta esas cookies aunque las emita este origen.
    let cookie = format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict{options}");
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).expect("Cookie de sesión válida"),
    );
}

fn session_data(session: Session) -> Json<serde_json::Value> {
    Json(json!({"data": session_value(session)}))
}

fn session_value(session: Session) -> serde_json::Value {
    json!({
        "username": session.account.username,
        "display_name": session.account.display_name,
        "is_admin": session.account.is_admin,
        "must_change_password": session.must_change_password
    })
}

fn auth_error(failure: Error) -> Response {
    let (status, message) = match failure {
        Error::InvalidUsername => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Usa letras sin acentos, números, puntos, guiones o guiones bajos en el usuario.",
        ),
        Error::InvalidDisplayName => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Escribe un nombre de hasta 100 caracteres en una sola línea.",
        ),
        Error::UsernameTaken => (StatusCode::CONFLICT, "Ese usuario ya existe."),
        Error::Forbidden => (
            StatusCode::FORBIDDEN,
            "Tu cuenta no tiene permiso para esta operación.",
        ),
        Error::InvalidCredentials => (
            StatusCode::UNAUTHORIZED,
            "El usuario o la contraseña son incorrectos.",
        ),
        Error::Unauthenticated => (StatusCode::UNAUTHORIZED, "Inicia sesión en Gennie."),
        Error::InvalidCurrentPassword => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "La contraseña actual es incorrecta.",
        ),
        Error::InvalidNewPassword => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "La contraseña debe tener al menos 12 caracteres.",
        ),
        Error::NewPasswordTooLong => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "La contraseña es demasiado larga. Prueba con una más corta.",
        ),
        Error::UnchangedPassword => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Elige una contraseña diferente de la actual.",
        ),
        Error::TooManyAttempts => (
            StatusCode::TOO_MANY_REQUESTS,
            "Demasiados intentos. Vuelve a intentarlo en un minuto.",
        ),
        Error::Unavailable => (
            StatusCode::SERVICE_UNAVAILABLE,
            "No se pudo comprobar el acceso. Inténtalo de nuevo.",
        ),
    };
    error(status, message)
}
