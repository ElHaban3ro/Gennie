//! Canal de Telegram con autorización local, diario y destinos independientes de la TUI.
mod api;
mod store;

use api::{Api, Bot, Error, Transport};
use gennie_core::{AppModule, AppState, Migration, Result};
use gennie_db::Database;
use serde::Serialize;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Duration,
};
pub use store::Exchange;
use store::Store;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Pending,
    Approved,
    Blocked,
}
impl Access {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "pending" => Ok(Self::Pending),
            "approved" => Ok(Self::Approved),
            "blocked" => Ok(Self::Blocked),
            _ => Err("Estado de usuario de Telegram inválido".into()),
        }
    }

    fn sql(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Blocked => "blocked",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pendiente",
            Self::Approved => "Aprobado",
            Self::Blocked => "Bloqueado",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Account {
    pub user_id: i64,
    pub name: String,
    pub username: Option<String>,
    pub profile_id: Option<String>,
    pub access: Access,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Overview {
    pub bot_id: Option<i64>,
    pub username: Option<String>,
    pub status: String,
    pub accounts: Vec<Account>,
    pub uncertain: u32,
}

type Respond =
    dyn Fn(Option<&str>, &[Exchange], &str, Arc<AtomicBool>) -> Result<String> + Send + Sync;

pub struct Telegram {
    token: Option<String>,
    respond: Arc<Respond>,
    shared: Arc<Shared>,
    worker: Mutex<Option<Worker>>,
}
struct Worker {
    stop: Arc<AtomicBool>,
    wake: mpsc::SyncSender<()>,
    handle: JoinHandle<()>,
}
#[derive(Default)]
struct Shared {
    identity: Mutex<Identity>,
    revision: AtomicU64,
}
#[derive(Default)]
struct Identity {
    bot_id: Option<i64>,
    username: Option<String>,
    status: String,
}
impl Shared {
    fn changed(&self) {
        self.revision.fetch_add(1, Ordering::Release);
    }

    fn status(&self, status: &str) {
        if let Ok(mut identity) = self.identity.lock()
            && identity.status != status
        {
            identity.status = status.into();
            self.changed();
        }
    }

    fn connected(&self, bot: &Bot) {
        if let Ok(mut identity) = self.identity.lock() {
            identity.bot_id = Some(bot.id);
            identity.username = bot.username.clone();
            identity.status = "Conectado".into();
            self.changed();
        }
    }
}

impl Telegram {
    pub fn new(
        token: Option<String>,
        respond: impl Fn(Option<&str>, &[Exchange], &str, Arc<AtomicBool>) -> Result<String>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        let shared = Arc::new(Shared::default());
        shared.status(if token.is_some() {
            "Telegram desactivado"
        } else {
            "Falta GENNIE_TELEGRAM_BOT_TOKEN en .env"
        });
        Self {
            token,
            respond: Arc::new(respond),
            shared,
            worker: Mutex::new(None),
        }
    }

    pub fn controller(&self, db: Database) -> Controller {
        Controller {
            store: Store(db),
            shared: self.shared.clone(),
        }
    }
}

impl AppModule for Telegram {
    fn name(&self) -> &'static str {
        "telegram"
    }

    fn migrations(&self) -> &'static [Migration] {
        &[Migration {
            version: 1,
            sql: include_str!("../migrations/0001_telegram.sql"),
        }]
    }

    fn start(&self, state: &AppState) -> Result<()> {
        let Some(token) = &self.token else {
            return Ok(());
        };
        let mut worker = self
            .worker
            .lock()
            .map_err(|_| "Worker de Telegram inválido")?;
        if worker.is_some() {
            return Ok(());
        }
        let api = match Api::new(token.clone()) {
            Ok(api) => api,
            Err(error) => {
                self.shared.status(&error.to_string());
                return Ok(());
            }
        };
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(state.config.database_path.with_extension("telegram.lock"));
        let lock = match lock.and_then(|file| {
            file.try_lock().map_err(std::io::Error::from)?;
            Ok(file)
        }) {
            Ok(lock) => lock,
            Err(_) => {
                self.shared
                    .status("No se pudo reservar el receptor de Telegram para esta base");
                return Ok(());
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let shared = self.shared.clone();
        let store = Store(state.db.clone());
        let reply = self.respond.clone();
        let (wake, signal) = mpsc::sync_channel(1);
        shared.status("Conectando con Telegram…");
        let handle = std::thread::Builder::new()
            .name("telegram".into())
            .spawn(move || {
                let _lock = lock;
                if let Err(error) =
                    work(&api, &store, &shared, &worker_stop, &signal, reply.as_ref())
                {
                    shared.status(error.label());
                }
            })?;
        *worker = Some(Worker { stop, wake, handle });
        Ok(())
    }

    fn stop(&self, _: &AppState) -> Result<()> {
        if let Some(worker) = self
            .worker
            .lock()
            .map_err(|_| "Worker de Telegram inválido")?
            .take()
        {
            worker.stop.store(true, Ordering::Release);
            let _ = worker.wake.try_send(());
            worker
                .handle
                .join()
                .map_err(|_| "El worker de Telegram terminó inesperadamente")?;
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Controller {
    store: Store,
    shared: Arc<Shared>,
}
impl Controller {
    pub fn revision(&self) -> u64 {
        self.shared.revision.load(Ordering::Acquire)
    }

    pub fn overview(&self) -> Result<Overview> {
        let identity = self
            .shared
            .identity
            .lock()
            .map_err(|_| "Estado de Telegram inválido")?;
        let (bot_id, username, status) = (
            identity.bot_id,
            identity.username.clone(),
            identity.status.clone(),
        );
        drop(identity);
        let (accounts, uncertain) = match bot_id {
            Some(bot) => (self.store.accounts(bot)?, self.store.uncertain(bot)?),
            None => (vec![], 0),
        };
        Ok(Overview {
            bot_id,
            username,
            status,
            accounts,
            uncertain,
        })
    }

    pub fn set_profile(&self, bot_id: i64, user_id: i64, profile_id: Option<&str>) -> Result<()> {
        let bot = self
            .shared
            .identity
            .lock()
            .map_err(|_| "Estado de Telegram inválido")?
            .bot_id;
        if bot != Some(bot_id) {
            return Err("La identidad del bot de Telegram cambió".into());
        }
        self.store.profile(bot_id, user_id, profile_id)?;
        self.shared.changed();
        Ok(())
    }

    pub fn set_access(&self, bot_id: i64, user_id: i64, access: Access) -> Result<()> {
        let bot = self
            .shared
            .identity
            .lock()
            .map_err(|_| "Estado de Telegram inválido")?
            .bot_id;
        if bot != Some(bot_id) || access == Access::Pending {
            return Err("Acción de acceso de Telegram inválida".into());
        }
        self.store.access(bot_id, user_id, access)?;
        self.shared.changed();
        Ok(())
    }
}

fn delay(signal: &mpsc::Receiver<()>, seconds: u64) {
    let _ = signal.recv_timeout(Duration::from_secs(seconds));
}

fn work(
    api: &dyn Transport,
    store: &Store,
    shared: &Shared,
    stop: &Arc<AtomicBool>,
    signal: &mpsc::Receiver<()>,
    reply: &Respond,
) -> std::result::Result<(), Error> {
    let bot = loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        match api.identity() {
            Ok(bot) if bot.id > 0 => break bot,
            Ok(_) => return Err(Error::Rejected),
            Err(error @ (Error::Unauthorized | Error::Rejected | Error::Conflict)) => {
                return Err(error);
            }
            Err(error) => {
                shared.status(error.label());
                delay(
                    signal,
                    if let Error::RateLimited(seconds) = error {
                        seconds
                    } else {
                        3
                    },
                );
            }
        }
    };
    if store.recover(bot.id).is_err() {
        shared.status("No se pudo recuperar el diario de Telegram");
        return Ok(());
    }
    shared.connected(&bot);
    let mut offset = None;
    while !stop.load(Ordering::Acquire) {
        for _ in 0..8 {
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            match step(api, store, &bot, stop, reply) {
                Ok(true) => shared.changed(),
                Ok(false) => break,
                Err(_) => {
                    shared.status("No se pudo guardar el estado de Telegram");
                    return Ok(());
                }
            }
        }
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        match api.updates(offset) {
            Ok(updates) => match store.ingest(bot.id, &updates) {
                Ok(next) => {
                    offset = next;
                    shared.status("Conectado");
                    if next.is_some() {
                        shared.changed();
                    }
                }
                Err(_) => {
                    shared.status("No se pudo guardar la entrada de Telegram");
                    delay(signal, 3);
                }
            },
            Err(error @ (Error::Unauthorized | Error::Conflict | Error::Rejected)) => {
                return Err(error);
            }
            Err(error) => {
                shared.status(error.label());
                delay(
                    signal,
                    if let Error::RateLimited(seconds) = error {
                        seconds
                    } else {
                        3
                    },
                );
            }
        }
    }
    Ok(())
}

fn step(
    api: &dyn Transport,
    store: &Store,
    bot: &Bot,
    stop: &Arc<AtomicBool>,
    reply: &Respond,
) -> Result<bool> {
    if let Some(job) = store.claim(bot.id, true)? {
        match api.send(&job.destination(), &job.text) {
            Ok(message_id) => store.sent(job.id, message_id)?,
            Err(Error::RateLimited(seconds)) => store.defer(job.id, seconds)?,
            Err(error) => store.failed(job.id, error == Error::Uncertain)?,
        }
        return Ok(true);
    }
    let Some(job) = store.claim(bot.id, false)? else {
        return Ok(false);
    };
    let command = job.text.split_whitespace().next().unwrap_or_default();
    let (text, remember, reset) = match command {
        "/nuevo" if bot.has_topics_enabled => {
            let name: String = job.text[command.len()..].trim().chars().filter(|c| !c.is_control()).take(128).collect();
            let name = if name.is_empty() { "Nueva conversación" } else { &name };
            let message = match api.create_topic(job.chat_id, name) {
                Ok(topic) => match bot.username.as_deref().filter(|name| name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')) {
                    Some(username) => format!("Creé el tema «{name}». Ábrelo aquí: https://t.me/{username}/{topic}"),
                    None => format!("Creé el tema «{name}». Ábrelo desde la lista de temas."),
                },
                Err(Error::Uncertain) => "Telegram no confirmó la creación. Revisa tus temas antes de volver a intentarlo.".into(),
                Err(_) => "Telegram rechazó la creación del tema. Puedes seguir conversando aquí.".into(),
            };
            (message, false, false)
        }
        "/nuevo" => ("Inicié una conversación nueva en este tema.".into(), false, true),
        "/start" | "/ayuda" => ("Escríbeme en este chat privado. Cada tema tiene su propio contexto. Usa /nuevo para empezar de cero en el tema actual.".into(), false, false),
        _ => {
            let history = store.history(bot.id, &job)?;
            match reply(job.profile_id.as_deref(), &history, &job.text, stop.clone()) {
                Ok(text) if !text.trim().is_empty() => (bounded_reply(&text), true, false),
                _ => ("Gennie no pudo generar una respuesta. Puedes enviar una nueva consulta.".into(), false, false),
            }
        }
    };
    store.ready(job.id, &text, remember, reset)?;
    Ok(true)
}

fn bounded_reply(text: &str) -> String {
    let text = text.trim();
    let mut units = 0;
    for (offset, character) in text.char_indices() {
        units += character.len_utf16();
        if units > 4_075 {
            return format!("{}\n\n[Respuesta recortada]", text[..offset].trim_end());
        }
    }
    text.into()
}

#[cfg(test)]
mod tests;
