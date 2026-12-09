//! Canal de Telegram con autorización local, diario y destinos independientes de la TUI.
mod api;
pub mod attachments;
mod audio;
pub mod channels;
mod formatting;
mod live;
mod live_identity;
pub mod live_relay;
mod store;
pub mod tools;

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
    integration: Option<Arc<channels::Integration>>,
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
            integration: None,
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

    fn optional_dependencies(&self) -> &'static [&'static str] {
        &["llm", "transcription", "tts"]
    }
    fn migrations(&self) -> &'static [Migration] {
        &[
            Migration {
                version: 1,
                sql: include_str!("../migrations/0001_telegram.sql"),
            },
            Migration {
                version: 2,
                sql: include_str!("../migrations/0002_channel_routes.sql"),
            },
            Migration {
                version: 3,
                sql: include_str!("../migrations/0003_live_channel_delivery.sql"),
            },
            Migration {
                version: 4,
                sql: include_str!("../migrations/0004_concise_delivery.sql"),
            },
            Migration {
                version: 5,
                sql: include_str!("../migrations/0005_formatted_delivery.sql"),
            },
            Migration {
                version: 6,
                sql: include_str!("../migrations/0006_audio_input.sql"),
            },
            Migration {
                version: 7,
                sql: include_str!("../migrations/0007_attachments.sql"),
            },
            Migration {
                version: 8,
                sql: include_str!("../migrations/0008_voice_replies.sql"),
            },
        ]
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
        let integration = self.integration.clone();
        let (wake, signal) = mpsc::sync_channel(1);
        shared.status("Conectando con Telegram…");
        let handle = std::thread::Builder::new()
            .name("telegram".into())
            .spawn(move || {
                let _lock = lock;
                if let Err(error) = work_integrated(
                    &api,
                    &store,
                    &shared,
                    &worker_stop,
                    &signal,
                    reply.as_ref(),
                    integration.as_ref(),
                ) {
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

    pub fn profile_in_use(&self, id: &str) -> Result<bool> {
        self.store.profile_in_use(id)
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

// Solo reintenta la lectura; nunca vuelve a enviar un efecto no confirmado.
fn conflict_delay(shared: &Shared, signal: &mpsc::Receiver<()>, attempts: &mut u32) {
    let seconds = 30_u64.saturating_mul(1_u64 << (*attempts).min(4)).min(300);
    *attempts = attempts.saturating_add(1);
    shared.status(&format!(
        "Conflicto con otro receptor o webhook de Telegram; nueva comprobación en {seconds} s"
    ));
    delay(signal, seconds);
}

#[cfg(test)]
fn work(
    api: &dyn Transport,
    store: &Store,
    shared: &Shared,
    stop: &Arc<AtomicBool>,
    signal: &mpsc::Receiver<()>,
    reply: &Respond,
) -> std::result::Result<(), Error> {
    work_integrated(api, store, shared, stop, signal, reply, None)
}
fn work_integrated(
    api: &dyn Transport,
    store: &Store,
    shared: &Shared,
    stop: &Arc<AtomicBool>,
    signal: &mpsc::Receiver<()>,
    reply: &Respond,
    integration: Option<&Arc<channels::Integration>>,
) -> std::result::Result<(), Error> {
    let mut conflicts = 0;
    let bot = loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        match api.identity() {
            Ok(bot) if bot.id > 0 => break bot,
            Ok(_) => return Err(Error::Rejected),
            Err(Error::Conflict) => conflict_delay(shared, signal, &mut conflicts),
            Err(error @ (Error::Unauthorized | Error::Rejected)) => {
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
    conflicts = 0;
    let mut offset = None;
    let mut generation: Option<channels::Generation> = None;
    let mut next_menu_poll = std::time::Instant::now();
    while !stop.load(Ordering::Acquire) {
        if generation.as_ref().is_some_and(|g| g.finished()) {
            if generation
                .take()
                .expect("Generación terminada")
                .finish(store)
                .is_err()
            {
                shared.status("No se pudo confirmar la respuesta generada de Telegram");
                return Ok(());
            }
            shared.changed();
        }
        if let Some(integration) = integration
            && store.forward_notices(bot.id, integration).is_err()
        {
            shared.status("No se pudieron preparar los avisos de Gennie para Telegram");
            delay(signal, 3);
            continue;
        }
        for _ in 0..8 {
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            match step_integrated(api, store, &bot, stop, reply, integration, &mut generation) {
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
        if generation.is_none()
            && std::time::Instant::now() >= next_menu_poll
            && let Some(live) = integration.and_then(|integration| integration.live.as_ref())
        {
            next_menu_poll = std::time::Instant::now() + std::time::Duration::from_secs(1);
            // El servicio de voz es opcional; un fallo de red no interrumpe al bot.
            if let Ok(Some(offer)) = live.poll_menu(bot.id) {
                generation =
                    channels::Generation::start_menu(live.clone(), store, bot.id, offer).ok();
            }
        }
        match api.updates(offset) {
            Ok(updates) => match store.ingest(bot.id, &updates) {
                Ok(next) => {
                    conflicts = 0;
                    offset = next.or(offset);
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
            Err(Error::Conflict) => conflict_delay(shared, signal, &mut conflicts),
            Err(error @ (Error::Unauthorized | Error::Rejected)) => {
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

#[cfg(test)]
fn step(
    api: &dyn Transport,
    store: &Store,
    bot: &Bot,
    stop: &Arc<AtomicBool>,
    reply: &Respond,
) -> Result<bool> {
    step_integrated(api, store, bot, stop, reply, None, &mut None)
}
fn step_integrated(
    api: &dyn Transport,
    store: &Store,
    bot: &Bot,
    stop: &Arc<AtomicBool>,
    reply: &Respond,
    integration: Option<&Arc<channels::Integration>>,
    generation: &mut Option<channels::Generation>,
) -> Result<bool> {
    if let Some(job) = store.claim(bot.id, true)? {
        let channels::Delivery { message, spoken } = match &job.formatted_reply {
            Some(value) => serde_json::from_str(value)?,
            None => channels::Delivery {
                message: formatting::Message::render(&job.text).bounded(),
                spoken: None,
            },
        };
        let result = if let Some(id) = job.attachment_id {
            api.send_attachment(&job.destination(), &store.attachment_for_delivery(id)?)
        } else {
            let voice = if job.voice_reply
                && let Some(synthesize) = integration.and_then(|i| i.synthesize.as_ref())
            {
                synthesize(&message.text, spoken.as_deref(), stop)
                    .ok()
                    .flatten()
            } else {
                None
            };
            if stop.load(Ordering::Acquire) || !store.delivery_allowed(job.id)? {
                store.defer(job.id, 0)?;
                return Ok(true);
            }
            let voice_result = voice
                .as_deref()
                .map(|bytes| api.send_voice(&job.destination(), bytes));
            match voice_result {
                None | Some(Err(Error::Rejected)) => {
                    if stop.load(Ordering::Acquire) || !store.delivery_allowed(job.id)? {
                        store.defer(job.id, 0)?;
                        return Ok(true);
                    }
                    api.send(&job.destination(), &message.text, &message.entities)
                }
                Some(result) => result,
            }
        };
        match result {
            Ok(message_id) => store.sent(job.id, message_id)?,
            Err(Error::RateLimited(seconds)) => store.defer(job.id, seconds)?,
            Err(error) => store.failed(job.id, error == Error::Uncertain)?,
        }
        return Ok(true);
    }
    if generation.is_some() {
        return Ok(false);
    }
    let Some(job) = store.claim(bot.id, false)? else {
        return Ok(false);
    };
    let command_text = if job.audio_input.is_some() || job.media_input.is_some() {
        ""
    } else {
        job.text.trim_start()
    };
    let command = command_text.split_whitespace().next().unwrap_or_default();
    let (text, remember, reset) = match command {
        "/live" => {
            let Some(live) = integration.and_then(|integration| integration.live.as_ref()) else {
                store.ready(
                    job.id,
                    "GPT Live aún no está configurado en Telegram.",
                    false,
                    false,
                )?;
                return Ok(true);
            };
            *generation = Some(channels::Generation::start_live(
                live.clone(),
                api,
                store,
                bot.id,
                &job,
            )?);
            return Ok(true);
        }

        "/new" if bot.has_topics_enabled => {
            let name: String = command_text[command.len()..]
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(128)
                .collect();
            let name = if name.is_empty() {
                "Nueva conversación"
            } else {
                &name
            };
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
        "/new" => (
            "Inicié una conversación nueva en este chat.".into(),
            false,
            true,
        ),
        "/start" | "/help" => {
            let help = if bot.has_topics_enabled {
                "Cada tema tiene su propio contexto. Usa /new Nombre para crear un tema."
            } else {
                "Escríbeme en este chat privado. Usa /new para empezar de cero."
            };
            let help = if integration.is_some_and(|integration| integration.live.is_some()) {
                format!("{help} Usa /live para hablar en tiempo real.")
            } else {
                help.into()
            };
            (help, false, false)
        }
        _ => {
            if let Some(integration) = integration {
                let request = store.channel_request(bot.id, &job)?;
                *generation = Some(channels::Generation::start(
                    job.id,
                    (*integration).clone(),
                    request,
                    job.audio_input.as_ref().map(|reference| audio::Ingress {
                        reference: reference.clone(),
                        download: api.audio_download(),
                        store: store.clone(),
                        bot: bot.id,
                        user: job.user_id,
                        id: job.id,
                    }),
                    job.media_input
                        .as_ref()
                        .map(|reference| attachments::Ingress {
                            reference: reference.clone(),
                            download: api.audio_download(),
                            store: store.clone(),
                            bot: bot.id,
                            user: job.user_id,
                            id: job.id,
                            root: integration.media_root.clone(),
                        }),
                )?);
                return Ok(true);
            }
            if job.audio_input.is_some() || job.media_input.is_some() {
                store.ready(job.id, "La transcripción local de audios no está disponible en esta integración de Telegram.", false, false)?;
                return Ok(true);
            }
            let history = store.history(bot.id, &job)?;
            let response = reply(job.profile_id.as_deref(), &history, &job.text, stop.clone());
            match response {
                Ok(text) if !text.trim().is_empty() => (bounded_reply(&text), true, false),
                _ => (
                    "Gennie no pudo generar una respuesta. Puedes enviar una nueva consulta."
                        .into(),
                    false,
                    false,
                ),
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
