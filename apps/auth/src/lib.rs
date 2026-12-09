//! Acceso local basado en el flujo de Metra, sobre la conexión SQLite de Gennie.
mod repository;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use gennie_db::{Database, Migration};
use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const ADMIN_USERNAME: &str = "admin";
const ADMIN_PASSWORD: &str = "1234";
const MAX_PASSWORD_BYTES: usize = 71;
const MIN_PASSWORD_CHARS: usize = 12;
const ATTEMPT_LIMIT: usize = 5;
const ATTEMPT_WINDOW: Duration = Duration::from_secs(60);
const DECOY_HASH: &str = "$2b$12$C6UzMDM.H6dfI/f/IKcEe.EFBLYbGxUq5vJqXMxLZ8HXCH.ClS0Iu";
const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: include_str!("../migrations/0001_access.sql"),
    },
    Migration {
        version: 2,
        sql: include_str!("../migrations/0002_profiles.sql"),
    },
];

type Attempts = HashMap<Option<i64>, Vec<Instant>>;

#[derive(Clone)]
pub struct Auth {
    db: Database,
    attempts: Arc<Mutex<Attempts>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidCredentials,
    InvalidUsername,
    InvalidDisplayName,
    UsernameTaken,
    Forbidden,
    InvalidCurrentPassword,
    InvalidNewPassword,
    NewPasswordTooLong,
    UnchangedPassword,
    Unauthenticated,
    TooManyAttempts,
    Unavailable,
}

#[derive(Clone)]
pub struct Account {
    pub username: String,
    pub display_name: Option<String>,
    pub is_admin: bool,
}

#[derive(Clone)]
pub struct Session {
    pub account: Account,
    pub must_change_password: bool,
}

pub struct OpenSession {
    pub session: Session,
    pub token: String,
}

impl Auth {
    pub fn open(db: Database) -> gennie_db::Result<Self> {
        db.migrate("auth", MIGRATIONS)?;
        if !repository::has_users(&db)? {
            let hash = bcrypt::non_truncating_hash(ADMIN_PASSWORD, bcrypt::DEFAULT_COST)?;
            repository::seed_admin(&db, ADMIN_USERNAME, &hash)?;
        }
        Ok(Self {
            db,
            attempts: Arc::default(),
        })
    }

    pub fn login(&self, username: &str, password: &str) -> Result<OpenSession, Error> {
        if username.trim().len() > 128 || !password_fits(password) {
            return Err(Error::InvalidCredentials);
        }
        let user = repository::credentials(&self.db, username.trim())?;
        self.take_attempt(user.as_ref().map(|user| user.id))?;
        // Todos los intentos admitidos pagan bcrypt, incluso si el nombre no existe.
        let hash = user
            .as_ref()
            .map_or(DECOY_HASH, |user| user.password_hash.as_str());
        if !verify(password, hash)? {
            return Err(Error::InvalidCredentials);
        }
        let user = user.ok_or(Error::InvalidCredentials)?;
        let token = new_token()?;
        repository::open_session(
            &self.db,
            &user,
            username.trim(),
            token_hash(&token).as_ref(),
        )?;
        self.attempts
            .lock()
            .map_err(|_| Error::Unavailable)?
            .remove(&Some(user.id));
        Ok(OpenSession {
            session: self.session(&token)?,
            token,
        })
    }

    pub fn session(&self, token: &str) -> Result<Session, Error> {
        validate_token(token)?;
        repository::session(&self.db, token_hash(token).as_ref())?.ok_or(Error::Unauthenticated)
    }

    pub fn change_password(
        &self,
        token: &str,
        current: &str,
        replacement: &str,
    ) -> Result<OpenSession, Error> {
        validate_token(token)?;
        validate_password(replacement)?;
        if !password_fits(current) {
            return Err(Error::InvalidCurrentPassword);
        }
        let session_hash = token_hash(token);
        let user = repository::session_credentials(&self.db, session_hash.as_ref())?
            .ok_or(Error::Unauthenticated)?;
        self.take_attempt(Some(user.id))?;
        if !verify(current, &user.password_hash)? {
            return Err(Error::InvalidCurrentPassword);
        }
        if current == replacement {
            return Err(Error::UnchangedPassword);
        }
        let password_hash = bcrypt::non_truncating_hash(replacement, bcrypt::DEFAULT_COST)
            .map_err(|_| Error::Unavailable)?;
        let token = new_token()?;
        repository::rotate_password(
            &self.db,
            &user,
            session_hash.as_ref(),
            &password_hash,
            token_hash(&token).as_ref(),
        )?;
        self.attempts
            .lock()
            .map_err(|_| Error::Unavailable)?
            .remove(&Some(user.id));
        Ok(OpenSession {
            session: self.session(&token)?,
            token,
        })
    }

    pub fn update_profile(
        &self,
        token: &str,
        username: &str,
        display_name: &str,
    ) -> Result<Session, Error> {
        validate_token(token)?;
        let (username, display_name) = profile_fields(username, display_name)?;
        repository::update_profile(&self.db, token_hash(token).as_ref(), username, display_name)
    }

    pub fn users(&self, token: &str) -> Result<Vec<Session>, Error> {
        validate_token(token)?;
        repository::users(&self.db, token_hash(token).as_ref())
    }

    pub fn create_user(
        &self,
        token: &str,
        username: &str,
        display_name: &str,
        password: &str,
    ) -> Result<Session, Error> {
        let session = self.session(token)?;
        if !session.account.is_admin || session.must_change_password {
            return Err(Error::Forbidden);
        }
        let (username, display_name) = profile_fields(username, display_name)?;
        validate_password(password)?;
        let hash = bcrypt::non_truncating_hash(password, bcrypt::DEFAULT_COST)
            .map_err(|_| Error::Unavailable)?;
        repository::create_user(
            &self.db,
            token_hash(token).as_ref(),
            username,
            display_name,
            &hash,
        )
    }

    pub fn logout(&self, token: &str) -> Result<(), Error> {
        validate_token(token)?;
        repository::logout(&self.db, token_hash(token).as_ref())?;
        Ok(())
    }

    fn take_attempt(&self, user_id: Option<i64>) -> Result<(), Error> {
        // Los nombres sin cuenta comparten un cupo para no crecer con identidades inventadas.
        let mut attempts = self.attempts.lock().map_err(|_| Error::Unavailable)?;
        let now = Instant::now();
        attempts.retain(|_, account| {
            account.retain(|attempt| now.duration_since(*attempt) < ATTEMPT_WINDOW);
            !account.is_empty()
        });
        let account = attempts.entry(user_id).or_default();
        if account.len() >= ATTEMPT_LIMIT {
            return Err(Error::TooManyAttempts);
        }
        account.push(now);
        Ok(())
    }
}

fn profile_fields<'a>(
    username: &'a str,
    display_name: &'a str,
) -> Result<(&'a str, Option<&'a str>), Error> {
    let username = username.trim();
    if username.is_empty()
        || username.len() > 128
        || !username
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(Error::InvalidUsername);
    }
    let display_name = display_name.trim();
    if display_name.chars().count() > 100 || display_name.chars().any(char::is_control) {
        return Err(Error::InvalidDisplayName);
    }
    Ok((username, (!display_name.is_empty()).then_some(display_name)))
}

fn validate_password(password: &str) -> Result<(), Error> {
    if password.len() > MAX_PASSWORD_BYTES {
        return Err(Error::NewPasswordTooLong);
    }
    if password.trim().chars().count() < MIN_PASSWORD_CHARS || password.contains('\0') {
        return Err(Error::InvalidNewPassword);
    }
    Ok(())
}

fn password_fits(password: &str) -> bool {
    password.len() <= MAX_PASSWORD_BYTES && !password.contains('\0')
}

fn verify(password: &str, hash: &str) -> Result<bool, Error> {
    bcrypt::non_truncating_verify(password, hash).map_err(|_| Error::Unavailable)
}

fn new_token() -> Result<String, Error> {
    let mut bytes = [0; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| Error::Unavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn validate_token(token: &str) -> Result<(), Error> {
    if token.len() == 43
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Ok(());
    }
    Err(Error::Unauthenticated)
}

fn token_hash(token: &str) -> ring::digest::Digest {
    digest(&SHA256, token.as_bytes())
}

impl From<gennie_db::Error> for Error {
    fn from(_: gennie_db::Error) -> Self {
        Self::Unavailable
    }
}
