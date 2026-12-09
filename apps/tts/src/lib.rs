mod answer;
pub mod narration;
use base64::Engine;
use gennie_configs::{VoiceMode, voice as settings};

use gennie_core::{AppModule, AppState, Migration, Result};
use serde::{Deserialize, Serialize};
pub use settings::Settings;
use std::{
    borrow::Cow,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub struct TtsModule {
    worker: Mutex<Option<Worker>>,
    inworld_api_key: Option<String>,
}
struct Worker {
    sender: SyncSender<CommandMessage>,
    events: Arc<Mutex<Receiver<Event>>>,
    settings: Arc<Mutex<Settings>>,
    next_utterance: Arc<AtomicU64>,
    generation: Arc<AtomicU64>,
    child: Arc<Mutex<Option<Child>>>,
    model_status: Arc<AtomicU8>,
    active: Arc<AtomicBool>,
    stopping: Arc<AtomicBool>,
    handle: JoinHandle<()>,
}
#[derive(Clone)]
pub struct Controller {
    sender: SyncSender<CommandMessage>,
    events: Arc<Mutex<Receiver<Event>>>,
    settings: Arc<Mutex<Settings>>,
    next_utterance: Arc<AtomicU64>,
    generation: Arc<AtomicU64>,
    child: Arc<Mutex<Option<Child>>>,
    model_status: Arc<AtomicU8>,
    active: Arc<AtomicBool>,
}
// El bloqueo del hijo serializa la reserva de una operación con la interrupción.
struct ActivityGuard {
    child: Arc<Mutex<Option<Child>>>,
    active: Arc<AtomicBool>,
}
impl ActivityGuard {
    fn begin(
        child: &Arc<Mutex<Option<Child>>>,
        active: &Arc<AtomicBool>,
        generation: &AtomicU64,
        expected: u64,
    ) -> Option<Self> {
        let lock = child.lock().ok()?;
        if generation.load(Ordering::SeqCst) != expected {
            return None;
        }
        active.store(true, Ordering::SeqCst);
        drop(lock);
        Some(Self {
            child: child.clone(),
            active: active.clone(),
        })
    }
}
impl Drop for ActivityGuard {
    fn drop(&mut self) {
        if let Ok(_lock) = self.child.lock() {
            self.active.store(false, Ordering::SeqCst);
        }
    }
}
enum CommandMessage {
    Preload(u64),
    Speak(u64, u64, String),
    Preview(u64, u64, Settings),
    VoiceNote {
        text: String,
        spoken: Option<String>,
        cancelled: Arc<AtomicBool>,
        result: SyncSender<Result<Option<Vec<u8>>>>,
    },
    Save(Settings),
    Shutdown,
}
#[derive(Debug)]
pub enum Event {
    PreloadFailed(String),
    Started(u64),
    Finished(u64),
    Failed(u64, String),
    Interrupted(u64),
    Saved(Settings),
    SaveFailed(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelStatus {
    Disabled,
    Unloaded,
    Loading,
    Ready,
    Failed,
}
impl ModelStatus {
    fn from_atomic(value: u8) -> Self {
        match value {
            1 => Self::Loading,
            2 => Self::Ready,
            3 => Self::Failed,
            _ => Self::Unloaded,
        }
    }
    fn atomic(self) -> u8 {
        match self {
            Self::Loading => 1,
            Self::Ready => 2,
            Self::Failed => 3,
            Self::Disabled | Self::Unloaded => 0,
        }
    }
}
#[derive(Serialize)]
struct SpeakRequest<'a> {
    text: &'a str,
    voice_note: bool,
    voice: &'a str,
    speed: f32,
    provider: &'a str,
    inworld_model: &'a str,
    inworld_language: &'a str,
    inworld_delivery: &'a str,
    inworld_normalization: &'a str,
}
#[derive(Deserialize)]
struct SpeakResponse {
    event: Option<String>,
    ok: Option<bool>,
    ogg: Option<String>,
    error: Option<String>,
}
struct Process {
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Default for TtsModule {
    fn default() -> Self {
        Self {
            worker: Mutex::new(None),
            inworld_api_key: None,
        }
    }
}
impl AppModule for TtsModule {
    fn name(&self) -> &'static str {
        "tts"
    }
    fn migrations(&self) -> &'static [Migration] {
        &[
            Migration {
                version: 1,
                sql: include_str!("../migrations/0001_preferences.sql"),
            },
            Migration {
                version: 2,
                sql: include_str!("../migrations/0002_unload_timeout.sql"),
            },
            Migration {
                version: 3,
                sql: include_str!("../migrations/0003_inworld.sql"),
            },
            Migration {
                version: 4,
                sql: include_str!("../migrations/0004_inworld_options.sql"),
            },
            Migration {
                version: 5,
                sql: include_str!("../migrations/0005_voice_speed.sql"),
            },
        ]
    }
    fn start(&self, state: &AppState) -> Result<()> {
        let mut guard = self.worker.lock().map_err(|_| "Worker TTS inválido")?;
        if guard.is_some() {
            return Ok(());
        }
        let initial = settings::load(&state.db)?;
        let db = state.db.clone();
        let (sender, receiver) = mpsc::sync_channel(8);
        let (event_sender, events) = mpsc::channel();
        let events = Arc::new(Mutex::new(events));
        let current = Arc::new(Mutex::new(initial));
        let next_utterance = Arc::new(AtomicU64::new(1));
        let generation = Arc::new(AtomicU64::new(0));
        let child = Arc::new(Mutex::new(None::<Child>));
        let model_status = Arc::new(AtomicU8::new(ModelStatus::Unloaded.atomic()));
        let active = Arc::new(AtomicBool::new(false));
        let stopping = Arc::new(AtomicBool::new(false));
        let startup_inworld = current
            .lock()
            .is_ok_and(|s| s.enabled && s.mode().ok() == Some(VoiceMode::Inworld));
        let worker_sender = sender.clone();
        let worker_settings = current.clone();
        let worker_child = child.clone();
        let worker_model_status = model_status.clone();
        let worker_active = active.clone();
        let worker_stopping = stopping.clone();
        let worker_generation = generation.clone();
        let inworld_api_key = self.inworld_api_key.clone();
        let handle = std::thread::Builder::new()
            .name("tts-playback".into())
            .spawn(move || {
                let mut process = None;
                let mut idle_since: Option<Instant> = None;
                while let Some(command) = receive_command(
                    &receiver,
                    &mut process,
                    &worker_child,
                    &worker_model_status,
                    &worker_settings,
                    &mut idle_since,
                    &worker_generation,
                ) {
                    if worker_stopping.load(Ordering::SeqCst)
                        || matches!(command, CommandMessage::Shutdown)
                    {
                        break;
                    }
                    match command {
                        CommandMessage::Preload(request_generation) => {
                            if worker_generation.load(Ordering::SeqCst) != request_generation {
                                continue;
                            }
                            let Ok(current_settings) = worker_settings.lock().map(|s| s.clone())
                            else {
                                continue;
                            };
                            if !current_settings.enabled {
                                continue;
                            }
                            let Some(_activity) = ActivityGuard::begin(
                                &worker_child,
                                &worker_active,
                                &worker_generation,
                                request_generation,
                            ) else {
                                continue;
                            };
                            let prepared = ensure_process(
                                &mut process,
                                &worker_child,
                                &worker_model_status,
                                &worker_generation,
                                request_generation,
                                inworld_api_key.as_deref(),
                            );
                            if prepared.is_ok()
                                && process.is_some()
                                && ModelStatus::from_atomic(
                                    worker_model_status.load(Ordering::SeqCst),
                                ) == ModelStatus::Ready
                            {
                                continue;
                            }
                            let result = prepared.and_then(|()| {
                                preload(
                                    &mut process,
                                    &worker_child,
                                    &worker_model_status,
                                    &worker_generation,
                                    request_generation,
                                    inworld_api_key.as_deref(),
                                    &current_settings,
                                )
                            });
                            if worker_generation.load(Ordering::SeqCst) != request_generation {
                                close_process(&mut process, &worker_child, &worker_model_status);
                                continue;
                            }
                            match result {
                                Ok(()) => idle_since = Some(Instant::now()),
                                Err(error) => {
                                    close_process(
                                        &mut process,
                                        &worker_child,
                                        &worker_model_status,
                                    );
                                    worker_model_status
                                        .store(ModelStatus::Failed.atomic(), Ordering::SeqCst);
                                    let _ =
                                        event_sender.send(Event::PreloadFailed(error.to_string()));
                                }
                            }
                        }
                        CommandMessage::Speak(id, request_generation, text) => {
                            if worker_generation.load(Ordering::SeqCst) != request_generation {
                                let _ = event_sender.send(Event::Interrupted(id));
                                continue;
                            }
                            let current = match worker_settings.lock() {
                                Ok(settings) => settings.clone(),
                                Err(_) => {
                                    let _ = event_sender.send(Event::Failed(
                                        id,
                                        "Ajustes TTS no disponibles".into(),
                                    ));
                                    continue;
                                }
                            };
                            if !current.enabled {
                                let _ = event_sender.send(Event::Finished(id));
                                continue;
                            }
                            let Some(_activity) = ActivityGuard::begin(
                                &worker_child,
                                &worker_active,
                                &worker_generation,
                                request_generation,
                            ) else {
                                let _ = event_sender.send(Event::Interrupted(id));
                                continue;
                            };
                            let _ = event_sender.send(Event::Started(id));
                            let result = speak(
                                &mut process,
                                &worker_child,
                                &worker_model_status,
                                &worker_generation,
                                request_generation,
                                (&text, &current, false),
                                inworld_api_key.as_deref(),
                            );
                            if worker_generation.load(Ordering::SeqCst) != request_generation {
                                close_process(&mut process, &worker_child, &worker_model_status);
                                let _ = event_sender.send(Event::Interrupted(id));
                                continue;
                            }
                            match result {
                                Ok(_) => {
                                    idle_since = Some(Instant::now());
                                    let _ = event_sender.send(Event::Finished(id));
                                }
                                Err(error) => {
                                    close_process(
                                        &mut process,
                                        &worker_child,
                                        &worker_model_status,
                                    );
                                    worker_model_status
                                        .store(ModelStatus::Failed.atomic(), Ordering::SeqCst);
                                    idle_since = None;
                                    let _ = event_sender.send(Event::Failed(id, error.to_string()));
                                }
                            }
                        }
                        CommandMessage::Preview(id, request_generation, settings) => {
                            if worker_generation.load(Ordering::SeqCst) != request_generation {
                                let _ = event_sender.send(Event::Interrupted(id));
                                continue;
                            }
                            let Some(_activity) = ActivityGuard::begin(
                                &worker_child,
                                &worker_active,
                                &worker_generation,
                                request_generation,
                            ) else {
                                let _ = event_sender.send(Event::Interrupted(id));
                                continue;
                            };
                            let _ = event_sender.send(Event::Started(id));
                            let result = speak(
                                &mut process,
                                &worker_child,
                                &worker_model_status,
                                &worker_generation,
                                request_generation,
                                ("Hola, soy Gennie. Así suena mi voz.", &settings, false),
                                inworld_api_key.as_deref(),
                            );
                            if worker_generation.load(Ordering::SeqCst) != request_generation {
                                close_process(&mut process, &worker_child, &worker_model_status);
                                let _ = event_sender.send(Event::Interrupted(id));
                                continue;
                            }
                            match result {
                                Ok(_) => {
                                    idle_since = Some(Instant::now());
                                    let _ = event_sender.send(Event::Finished(id));
                                }
                                Err(error) => {
                                    close_process(
                                        &mut process,
                                        &worker_child,
                                        &worker_model_status,
                                    );
                                    worker_model_status
                                        .store(ModelStatus::Failed.atomic(), Ordering::SeqCst);
                                    idle_since = None;
                                    let _ = event_sender.send(Event::Failed(id, error.to_string()));
                                }
                            }
                        }
                        CommandMessage::VoiceNote {
                            text,
                            spoken,
                            cancelled,
                            result,
                        } => {
                            let outcome = (|| {
                                if cancelled.load(Ordering::Acquire) {
                                    return Ok(None);
                                }
                                let current = worker_settings
                                    .lock()
                                    .map_err(|_| "Ajustes TTS no disponibles")?
                                    .clone();
                                if !current.enabled {
                                    return Ok(None);
                                }
                                let text = voice_note_text(&text, spoken.as_deref(), &current);
                                if text.is_empty() {
                                    return Ok(None);
                                }
                                // La cancelación de reproducción local pertenece a otro canal.
                                let generation = AtomicU64::new(0);
                                let response = speak(
                                    &mut process,
                                    &worker_child,
                                    &worker_model_status,
                                    &generation,
                                    0,
                                    (text.as_ref(), &current, true),
                                    inworld_api_key.as_deref(),
                                );
                                let audio = match response {
                                    Ok(audio) => {
                                        idle_since = Some(Instant::now());
                                        audio
                                    }
                                    Err(error) => {
                                        close_process(
                                            &mut process,
                                            &worker_child,
                                            &worker_model_status,
                                        );
                                        idle_since = None;
                                        return Err(error);
                                    }
                                };
                                decode_voice_note(audio).map(Some)
                            })();
                            let _ = result.send(outcome);
                        }
                        CommandMessage::Save(next) => match settings::save(&db, &next) {
                            Ok(()) => {
                                let provider_changed =
                                    worker_settings.lock().is_ok_and(|saved| *saved != next);
                                if let Ok(mut saved) = worker_settings.lock() {
                                    *saved = next.clone();
                                }
                                if !next.enabled || provider_changed {
                                    close_process(
                                        &mut process,
                                        &worker_child,
                                        &worker_model_status,
                                    );
                                    idle_since = None;
                                }
                                if next.enabled
                                    && next.mode().ok() == Some(VoiceMode::Inworld)
                                    && provider_changed
                                {
                                    let _ = worker_sender.try_send(CommandMessage::Preload(
                                        worker_generation.load(Ordering::SeqCst),
                                    ));
                                }
                                let _ = event_sender.send(Event::Saved(next));
                            }
                            Err(error) => {
                                let _ = event_sender.send(Event::SaveFailed(error.to_string()));
                            }
                        },
                        CommandMessage::Shutdown => break,
                    }
                }
                close_process(&mut process, &worker_child, &worker_model_status);
            })?;
        if startup_inworld {
            let _ = sender.try_send(CommandMessage::Preload(0));
        }
        *guard = Some(Worker {
            sender,
            events,
            settings: current,
            next_utterance,
            generation,
            child,
            model_status,
            active,
            stopping,
            handle,
        });
        Ok(())
    }
    fn stop(&self, _state: &AppState) -> Result<()> {
        let worker = self
            .worker
            .lock()
            .map_err(|_| "Worker TTS inválido")?
            .take();
        if let Some(worker) = worker {
            worker.stopping.store(true, Ordering::SeqCst);
            let _ = worker.sender.try_send(CommandMessage::Shutdown);
            if let Ok(mut child) = worker.child.lock()
                && let Some(child) = child.as_mut()
            {
                let _ = child.kill();
            }
            drop(worker.sender);
            worker
                .handle
                .join()
                .map_err(|_| "Worker TTS terminó inesperadamente")?;
        }
        Ok(())
    }
}

fn receive_command(
    receiver: &Receiver<CommandMessage>,
    process: &mut Option<Process>,
    child: &Arc<Mutex<Option<Child>>>,
    model_status: &AtomicU8,
    settings: &Arc<Mutex<Settings>>,
    idle_since: &mut Option<Instant>,
    generation: &AtomicU64,
) -> Option<CommandMessage> {
    loop {
        if process.is_some() {
            let (timeout, remote) = match settings.lock() {
                Ok(settings) if settings.mode().ok() == Some(VoiceMode::Inworld) => {
                    (Some(Duration::from_secs(480)), true)
                }
                Ok(settings) => (settings.unload_seconds.map(Duration::from_secs), false),
                Err(_) => return None,
            };
            if let Some(timeout) = timeout {
                let remaining =
                    timeout.saturating_sub(idle_since.unwrap_or_else(Instant::now).elapsed());
                if remaining.is_zero() {
                    close_process(process, child, model_status);
                    *idle_since = None;
                    if remote {
                        return Some(CommandMessage::Preload(generation.load(Ordering::SeqCst)));
                    }
                    continue;
                }
                match receiver.recv_timeout(remaining) {
                    Ok(command) => return Some(command),
                    Err(RecvTimeoutError::Timeout) => {
                        close_process(process, child, model_status);
                        *idle_since = None;
                        if remote {
                            return Some(CommandMessage::Preload(
                                generation.load(Ordering::SeqCst),
                            ));
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => return None,
                }
            } else {
                return receiver.recv().ok();
            }
        } else {
            return receiver.recv().ok();
        }
    }
}
impl TtsModule {
    pub fn with_inworld_api_key(key: Option<String>) -> Self {
        Self {
            worker: Mutex::new(None),
            inworld_api_key: key,
        }
    }
    pub fn controller(&self) -> Result<Controller> {
        let guard = self.worker.lock().map_err(|_| "Worker TTS inválido")?;
        let worker = guard.as_ref().ok_or("TTS no iniciado")?;
        Ok(Controller {
            sender: worker.sender.clone(),
            events: worker.events.clone(),
            settings: worker.settings.clone(),
            next_utterance: worker.next_utterance.clone(),
            generation: worker.generation.clone(),
            child: worker.child.clone(),
            model_status: worker.model_status.clone(),
            active: worker.active.clone(),
        })
    }
}
impl Controller {
    pub fn resident_bytes(&self) -> Option<u64> {
        let mut guard = self.child.lock().ok()?;
        let Some(child) = guard.as_mut() else {
            return Some(0);
        };
        if child.try_wait().ok()?.is_some() {
            return Some(0);
        }
        gennie_core::process_resident_bytes(child.id())
    }

    pub fn model_status(&self) -> ModelStatus {
        let mut status = ModelStatus::from_atomic(self.model_status.load(Ordering::SeqCst));
        if matches!(status, ModelStatus::Loading | ModelStatus::Ready)
            && self
                .child
                .lock()
                .ok()
                .and_then(|mut child| {
                    child
                        .as_mut()
                        .and_then(|child| child.try_wait().ok().flatten())
                })
                .is_some()
        {
            status = ModelStatus::Failed;
            self.model_status.store(status.atomic(), Ordering::SeqCst);
        }
        if status == ModelStatus::Unloaded && !self.settings().enabled {
            ModelStatus::Disabled
        } else {
            status
        }
    }
    pub fn settings(&self) -> Settings {
        self.settings.lock().map(|s| s.clone()).unwrap_or_default()
    }
    pub fn expressive_voice_enabled(&self) -> bool {
        expressive_voice_enabled(&self.settings())
    }
    pub fn speak(&self, text: &str) -> Result<Option<u64>> {
        if text.trim().is_empty() || !self.settings().enabled {
            return Ok(None);
        }
        let id = self.next_utterance.fetch_add(1, Ordering::Relaxed);
        let generation = self.generation.load(Ordering::SeqCst);
        self.sender
            .try_send(CommandMessage::Speak(id, generation, text.to_owned()))
            .map_err(|_| "Cola de voz ocupada")?;
        Ok(Some(id))
    }
    pub fn synthesize_voice_note(
        &self,
        raw: &str,
        spoken: Option<&str>,
        stopping: &AtomicBool,
    ) -> Result<Option<Vec<u8>>> {
        let text = speech_text(raw);
        if !self.settings().enabled || stopping.load(Ordering::Acquire) {
            return Ok(None);
        }
        let (result, receiver) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.sender
            .try_send(CommandMessage::VoiceNote {
                text,
                spoken: spoken.map(str::to_owned),
                cancelled: cancelled.clone(),
                result,
            })
            .map_err(|_| "Cola de voz ocupada")?;
        let limit = Instant::now() + Duration::from_secs(60);
        while !stopping.load(Ordering::Acquire) && Instant::now() < limit {
            match receiver.recv_timeout(Duration::from_millis(100)) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err("TTS no disponible".into()),
            }
        }
        cancelled.store(true, Ordering::Release);
        Err("La síntesis de la nota de voz no terminó a tiempo".into())
    }

    pub fn preload(&self) -> Result<()> {
        if !self.settings().enabled
            || matches!(
                self.model_status(),
                ModelStatus::Loading | ModelStatus::Ready
            )
        {
            return Ok(());
        }
        let generation = self.generation.load(Ordering::SeqCst);
        self.sender
            .try_send(CommandMessage::Preload(generation))
            .map_err(|_| "Cola de voz ocupada".into())
    }
    pub fn preview(&self, settings: Settings) -> Result<u64> {
        settings.validate()?;
        let id = self.next_utterance.fetch_add(1, Ordering::Relaxed);
        let generation = self.generation.load(Ordering::SeqCst);
        self.sender
            .try_send(CommandMessage::Preview(id, generation, settings))
            .map_err(|_| "Cola de voz ocupada")?;
        Ok(id)
    }
    pub fn save(&self, next: Settings) -> Result<()> {
        next.validate()?;
        self.sender
            .try_send(CommandMessage::Save(next))
            .map_err(|_| "No se pudieron enviar los ajustes TTS".into())
    }
    pub fn interrupt(&self) -> Result<()> {
        let mut guard = self.child.lock().map_err(|_| "Proceso TTS inválido")?;
        self.generation.fetch_add(1, Ordering::SeqCst);
        if self.active.load(Ordering::SeqCst) {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            self.model_status
                .store(ModelStatus::Unloaded.atomic(), Ordering::SeqCst);
        }
        Ok(())
    }
    pub fn poll(&self) -> Vec<Event> {
        self.events
            .lock()
            .map(|events| events.try_iter().collect())
            .unwrap_or_default()
    }
}

fn python_path() -> Result<std::path::PathBuf> {
    let home = std::env::var_os("HOME").ok_or("HOME no disponible para Kokoro")?;
    let path =
        std::path::PathBuf::from(home).join("Library/Application Support/soc/tts/.venv/bin/python");
    if !path.is_file() {
        return Err("Kokoro no está instalado; consulta la configuración TTS".into());
    }
    Ok(path)
}
fn model_cache() -> Result<std::path::PathBuf> {
    let home = std::env::var_os("HOME").ok_or("HOME no disponible para Kokoro")?;
    Ok(std::path::PathBuf::from(home).join("Library/Application Support/AIModels/huggingface"))
}
fn speak(
    process: &mut Option<Process>,
    child: &Arc<Mutex<Option<Child>>>,
    model_status: &AtomicU8,
    generation: &AtomicU64,
    request_generation: u64,
    request: (&str, &Settings, bool),
    inworld_api_key: Option<&str>,
) -> Result<Option<String>> {
    let (text, settings, voice_note) = request;
    if settings.mode().ok() == Some(VoiceMode::Inworld) && inworld_api_key.is_none() {
        return Err("Falta INWORLD_API_KEY para usar Inworld".into());
    }
    ensure_process(
        process,
        child,
        model_status,
        generation,
        request_generation,
        inworld_api_key,
    )?;
    let process = process.as_mut().ok_or("Proceso TTS no disponible")?;
    serde_json::to_writer(
        &mut process.stdin,
        &SpeakRequest {
            text,
            voice_note,
            voice: if settings.mode().ok() == Some(VoiceMode::Inworld) {
                &settings.inworld_voice
            } else {
                &settings.voice
            },
            provider: &settings.provider,
            inworld_model: &settings.inworld_model,
            inworld_language: &settings.inworld_language,
            inworld_delivery: &settings.inworld_delivery,
            inworld_normalization: &settings.inworld_normalization,
            speed: settings.speed_percent as f32 / 100.0,
        },
    )?;
    process.stdin.write_all(b"\n")?;
    process.stdin.flush()?;
    read_speak_response(
        &mut process.stdout,
        model_status,
        generation,
        request_generation,
    )
}

fn preload(
    process: &mut Option<Process>,
    child: &Arc<Mutex<Option<Child>>>,
    model_status: &AtomicU8,
    generation: &AtomicU64,
    request_generation: u64,
    inworld_api_key: Option<&str>,
    settings: &Settings,
) -> Result<()> {
    if settings.mode().ok() == Some(VoiceMode::Inworld) && inworld_api_key.is_none() {
        return Err("Falta INWORLD_API_KEY para usar Inworld".into());
    }
    ensure_process(
        process,
        child,
        model_status,
        generation,
        request_generation,
        inworld_api_key,
    )?;
    let process = process.as_mut().ok_or("Proceso TTS no disponible")?;
    let request = if settings.mode()? == VoiceMode::Kokoro {
        serde_json::json!({"command":"load"})
    } else {
        serde_json::json!({"command":"load", "provider":settings.provider,
        "voice": settings.inworld_voice, "speed": settings.speed_percent as f32 / 100.0,
        "inworld_model": settings.inworld_model, "inworld_language": settings.inworld_language,
        "inworld_delivery": settings.inworld_delivery, "inworld_normalization": settings.inworld_normalization})
    };
    serde_json::to_writer(&mut process.stdin, &request)?;
    process.stdin.write_all(b"\n")?;
    process.stdin.flush()?;
    read_speak_response(
        &mut process.stdout,
        model_status,
        generation,
        request_generation,
    )
    .map(|_| ())
}

fn ensure_process(
    process: &mut Option<Process>,
    child: &Arc<Mutex<Option<Child>>>,
    model_status: &AtomicU8,
    generation: &AtomicU64,
    request_generation: u64,
    inworld_api_key: Option<&str>,
) -> Result<()> {
    ensure_process_with(
        process,
        child,
        model_status,
        generation,
        request_generation,
        || {
            Ok(Command::new(python_path()?)
                .arg("-u")
                .arg("-c")
                .arg(include_str!("../python/worker.py"))
                .env("HF_HOME", model_cache()?)
                .env("INWORLD_API_KEY", inworld_api_key.unwrap_or(""))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()?)
        },
    )
}

fn ensure_process_with(
    process: &mut Option<Process>,
    child: &Arc<Mutex<Option<Child>>>,
    model_status: &AtomicU8,
    generation: &AtomicU64,
    request_generation: u64,
    spawn: impl FnOnce() -> Result<Child>,
) -> Result<()> {
    let mut child_guard = child.lock().map_err(|_| "Proceso TTS inválido")?;
    if generation.load(Ordering::SeqCst) != request_generation {
        return Err("Reproducción interrumpida".into());
    }
    if process.is_some()
        && match child_guard.as_mut() {
            Some(child) => child.try_wait()?.is_some(),
            None => true,
        }
    {
        *process = None;
        *child_guard = None;
        model_status.store(ModelStatus::Unloaded.atomic(), Ordering::SeqCst);
    }
    if process.is_none() {
        model_status.store(ModelStatus::Loading.atomic(), Ordering::SeqCst);
        let mut spawned = spawn()?;
        let stdin = spawned.stdin.take().ok_or("TTS sin entrada")?;
        let stdout = spawned.stdout.take().ok_or("TTS sin salida")?;
        *child_guard = Some(spawned);
        *process = Some(Process {
            stdin,
            stdout: BufReader::new(stdout),
        });
    }
    drop(child_guard);
    Ok(())
}

fn read_speak_response(
    reader: &mut impl BufRead,
    model_status: &AtomicU8,
    generation: &AtomicU64,
    request_generation: u64,
) -> Result<Option<String>> {
    loop {
        let mut response = String::new();
        if reader.read_line(&mut response)? == 0 {
            return Err("El proceso de voz terminó sin respuesta".into());
        }
        let response: SpeakResponse = serde_json::from_str(&response).map_err(|error| {
            let category = match error.classify() {
                serde_json::error::Category::Io => "entrada/salida",
                serde_json::error::Category::Syntax => "sintaxis JSON",
                serde_json::error::Category::Data => "estructura JSON",
                serde_json::error::Category::Eof => "JSON incompleto",
            };
            format!("Respuesta inválida del proceso de voz ({category})")
        })?;
        if generation.load(Ordering::SeqCst) != request_generation {
            return Err("Reproducción interrumpida".into());
        }
        if response.event.as_deref() == Some("loaded") {
            model_status.store(ModelStatus::Ready.atomic(), Ordering::SeqCst);
            continue;
        }
        return match response.ok {
            Some(true) => Ok(response.ogg),
            Some(false) => Err(format!(
                "Voz: {}",
                response
                    .error
                    .unwrap_or_else(|| "error de reproducción".into())
            )
            .into()),
            None => Err("Respuesta inválida del proceso de voz (sin estado)".into()),
        };
    }
}
fn decode_voice_note(encoded: Option<String>) -> Result<Vec<u8>> {
    let audio = base64::engine::general_purpose::STANDARD
        .decode(encoded.ok_or("El proveedor no devolvió una nota de voz")?)?;
    if !audio.starts_with(b"OggS") {
        return Err("El proveedor devolvió una nota de voz inválida".into());
    }
    Ok(audio)
}

fn close_process(
    process: &mut Option<Process>,
    child: &Arc<Mutex<Option<Child>>>,
    model_status: &AtomicU8,
) {
    process.take();
    if let Ok(mut child) = child.lock()
        && let Some(mut child) = child.take()
    {
        let _ = child.kill();
        let _ = child.wait();
    }
    model_status.store(ModelStatus::Unloaded.atomic(), Ordering::SeqCst);
}

fn expressive_voice_enabled(settings: &Settings) -> bool {
    settings.enabled && settings.provider == "inworld" && settings.inworld_model == "inworld-tts-2"
}

fn voice_note_text<'a>(
    text: &'a str,
    spoken: Option<&'a str>,
    settings: &Settings,
) -> Cow<'a, str> {
    if !expressive_voice_enabled(settings) {
        return Cow::Borrowed(text);
    }
    let spoken = spoken.map(str::trim).filter(|voice| !voice.is_empty());
    if let Some(voice) = spoken
        && voice.starts_with('[')
    {
        return Cow::Borrowed(voice);
    }
    let words = spoken.unwrap_or(text);
    if words.is_empty() {
        return Cow::Borrowed(words);
    }
    Cow::Owned(format!(
        "[Speak conversationally, with a relaxed cadence and gentle emphasis where it helps clarity] {words}"
    ))
}

pub fn speech_text(raw: &str) -> String {
    answer::prepare(raw).text
}

#[cfg(test)]
mod tests {
    use super::*;
    use gennie_config::Config;
    use gennie_core::Shutdown;
    use gennie_db::Database;
    use std::{
        path::PathBuf,
        time::{Duration, Instant},
    };

    fn state() -> AppState {
        AppState {
            config: Arc::new(Config {
                database_path: PathBuf::from("unused"),
                db_busy_timeout_ms: 500,
            }),
            db: Database::memory().unwrap(),
            shutdown: Shutdown::default(),
        }
    }
    #[test]
    fn voice_notes_keep_inworld_guidance_only_with_expressive_model() {
        let mut settings = Settings {
            enabled: true,
            provider: "inworld".into(),
            inworld_model: "inworld-tts-2".into(),
            ..Settings::default()
        };
        let written = "Podemos seguir.";
        let spoken = r#"[warmly, with a conversational cadence] Podemos seguir. <break time="0.3s"/> [more softly] Cuando quieras."#;
        assert_eq!(voice_note_text(written, Some(spoken), &settings), spoken);
        for unsteered in [Some(written), None] {
            let guided = voice_note_text(written, unsteered, &settings);
            assert!(
                guided.starts_with('['),
                "El audio llegó al sintetizador sin guía: {guided}"
            );
            assert!(guided.ends_with(written));
        }
        assert_eq!(voice_note_text("", None, &settings), "");
        settings.inworld_model = "inworld-tts-2-flash".into();
        assert_eq!(voice_note_text(written, Some(spoken), &settings), written);
        settings.provider = "kokoro".into();
        assert_eq!(voice_note_text(written, Some(spoken), &settings), written);
    }

    #[test]
    fn worker_reports_loaded_before_playback_finishes() {
        let status = AtomicU8::new(ModelStatus::Loading.atomic());
        let generation = AtomicU64::new(0);
        let mut output = std::io::Cursor::new(b"{\"event\":\"loaded\"}\n{\"ok\":true}\n");
        read_speak_response(&mut output, &status, &generation, 0).unwrap();
        assert_eq!(
            ModelStatus::from_atomic(status.load(Ordering::SeqCst)),
            ModelStatus::Ready
        );
    }
    #[test]
    fn invalid_worker_responses_report_only_a_safe_category() {
        let status = AtomicU8::new(ModelStatus::Loading.atomic());
        let generation = AtomicU64::new(0);
        for (line, category) in [
            ("PRIVATE TEXT\n", "sintaxis JSON"),
            ("{\"ok\":\"PRIVATE TEXT\"}\n", "estructura JSON"),
            ("{\"ok\":\n", "JSON incompleto"),
            ("{\"secret\":\"PRIVATE TEXT\"}\n", "sin estado"),
        ] {
            let error =
                read_speak_response(&mut std::io::Cursor::new(line), &status, &generation, 0)
                    .unwrap_err()
                    .to_string();
            assert!(error.contains(category), "{error}");
            assert!(!error.contains("PRIVATE TEXT"));
        }
    }
    #[cfg(unix)]
    #[test]
    fn preload_confirms_model_without_sending_speech() {
        let mut spawned = Command::new("/bin/sh")
            .arg("-c")
            .arg("IFS= read -r request; test \"$request\" = '{\"command\":\"load\"}' || exit 2; printf '{\"event\":\"loaded\"}\\n{\"ok\":true}\\n'; IFS= read -r unused")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut process = Some(Process {
            stdin: spawned.stdin.take().unwrap(),
            stdout: BufReader::new(spawned.stdout.take().unwrap()),
        });
        let child = Arc::new(Mutex::new(Some(spawned)));
        let status = AtomicU8::new(ModelStatus::Loading.atomic());
        let generation = AtomicU64::new(0);
        preload(
            &mut process,
            &child,
            &status,
            &generation,
            0,
            None,
            &Settings::default(),
        )
        .unwrap();
        assert_eq!(
            ModelStatus::from_atomic(status.load(Ordering::SeqCst)),
            ModelStatus::Ready
        );
        assert!(process.is_some());
        close_process(&mut process, &child, &status);
    }
    #[cfg(unix)]
    #[test]
    fn replaces_exited_child_before_next_request() {
        let mut spawned = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut process = Some(Process {
            stdin: spawned.stdin.take().unwrap(),
            stdout: BufReader::new(spawned.stdout.take().unwrap()),
        });
        spawned.kill().unwrap();
        spawned.wait().unwrap();
        assert_eq!(
            process
                .as_mut()
                .unwrap()
                .stdin
                .write_all(b"test\n")
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::BrokenPipe
        );
        let child = Arc::new(Mutex::new(Some(spawned)));
        let status = AtomicU8::new(ModelStatus::Ready.atomic());
        let generation = AtomicU64::new(1);
        ensure_process_with(&mut process, &child, &status, &generation, 1, || {
            Ok(Command::new("/bin/cat")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?)
        })
        .unwrap();
        assert!(
            child
                .lock()
                .unwrap()
                .as_mut()
                .unwrap()
                .try_wait()
                .unwrap()
                .is_none()
        );
        close_process(&mut process, &child, &status);
    }
    #[test]
    fn settings_survive_module_restart_and_stop_with_controller_held() {
        let state = state();
        let module = TtsModule::default();
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        module.start(&state).unwrap();
        let controller = module.controller().unwrap();
        assert_eq!(controller.settings(), Settings::default());
        let next = Settings {
            provider: "kokoro".into(),
            inworld_voice: "Ashley".into(),
            inworld_model: "inworld-tts-2-flash".into(),
            inworld_language: "es-CO".into(),
            inworld_delivery: "BALANCED".into(),
            inworld_normalization: "AUTO".into(),
            enabled: false,
            voice: "em_alex".into(),
            speed_percent: 115,
            unload_seconds: None,
        };
        controller.save(next.clone()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(event) = controller.poll().into_iter().next() {
                assert!(matches!(event, Event::Saved(saved) if saved == next));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        module.stop(&state).unwrap();
        module.start(&state).unwrap();
        assert_eq!(module.controller().unwrap().settings(), next);
        assert!(
            module
                .controller()
                .unwrap()
                .save(Settings {
                    speed_percent: 200,
                    ..next
                })
                .is_err()
        );
        module.stop(&state).unwrap();
    }
    #[test]
    fn migration_keeps_voice_preferences_and_adds_default_timeout() {
        let state = state();
        let module = TtsModule::default();
        state
            .db
            .migrate(module.name(), &module.migrations()[..1])
            .unwrap();
        state.db.with_connection(|db| {
            db.execute(
                "UPDATE tts_preferences SET enabled=0, voice='em_santa', speed_percent=120 WHERE id=1",
                [],
            )?;
            Ok(())
        }).unwrap();
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        assert_eq!(
            settings::load(&state.db).unwrap(),
            Settings {
                provider: "kokoro".into(),
                inworld_voice: "Ashley".into(),
                inworld_model: "inworld-tts-2-flash".into(),
                inworld_language: "es-CO".into(),
                inworld_delivery: "BALANCED".into(),
                inworld_normalization: "AUTO".into(),
                enabled: false,
                voice: "em_santa".into(),
                speed_percent: 120,
                unload_seconds: Some(600),
            }
        );
        for valid in [Some(60), Some(7200), None] {
            let next = Settings {
                unload_seconds: valid,
                ..Settings::default()
            };
            settings::save(&state.db, &next).unwrap();
            assert_eq!(settings::load(&state.db).unwrap(), next);
        }
        for invalid in [Some(0), Some(61), Some(7201)] {
            assert!(
                Settings {
                    unload_seconds: invalid,
                    ..Settings::default()
                }
                .validate()
                .is_err()
            );
        }
    }
    #[test]
    fn inworld_settings_survive_restart_and_require_a_key_for_speech() {
        let state = state();
        let module = TtsModule::default();
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        let selected = Settings {
            provider: "inworld".into(),
            inworld_voice: "Olivia".into(),
            ..Settings::default()
        };
        settings::save(&state.db, &selected).unwrap();
        module.start(&state).unwrap();
        let controller = module.controller().unwrap();
        assert_eq!(controller.settings(), selected);
        let id = controller.preview(selected).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            for event in controller.poll() {
                if let Event::Failed(actual, message) = event {
                    assert_eq!(actual, id);
                    assert!(message.contains("INWORLD_API_KEY"));
                    module.stop(&state).unwrap();
                    return;
                }
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn inworld_options_and_speed_survive_migration_and_reopen() {
        let state = state();
        let module = TtsModule::default();
        state
            .db
            .migrate(module.name(), &module.migrations()[..3])
            .unwrap();
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        let selected = Settings {
            provider: "inworld".into(),
            inworld_model: "inworld-tts-2".into(),
            inworld_language: "es-CO".into(),
            inworld_delivery: "CREATIVE".into(),
            inworld_normalization: "OFF".into(),
            speed_percent: 150,
            ..Settings::default()
        };
        settings::save(&state.db, &selected).unwrap();
        assert_eq!(settings::load(&state.db).unwrap(), selected);
        assert!(
            Settings {
                provider: "kokoro".into(),
                ..selected
            }
            .validate()
            .is_err()
        );
    }
    #[test]
    fn interrupt_discards_queued_audio_without_loading_kokoro() {
        let state = state();
        let module = TtsModule::default();
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        module.start(&state).unwrap();
        let controller = module.controller().unwrap();
        let old_generation = controller.generation.load(Ordering::SeqCst);
        controller.interrupt().unwrap();
        let id = controller.next_utterance.fetch_add(1, Ordering::Relaxed);
        controller
            .sender
            .try_send(CommandMessage::Speak(
                id,
                old_generation,
                "Texto viejo".into(),
            ))
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(event) = controller.poll().into_iter().next() {
                assert!(matches!(event, Event::Interrupted(interrupted) if interrupted == id));
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        module.stop(&state).unwrap();
    }
    #[cfg(unix)]
    #[test]
    fn idle_expiration_closes_owned_child_before_next_command() {
        let mut spawned = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut process = Some(Process {
            stdin: spawned.stdin.take().unwrap(),
            stdout: BufReader::new(spawned.stdout.take().unwrap()),
        });
        let child = Arc::new(Mutex::new(Some(spawned)));
        let (sender, receiver) = mpsc::sync_channel(1);
        sender.send(CommandMessage::Shutdown).unwrap();
        let settings = Arc::new(Mutex::new(Settings {
            unload_seconds: Some(60),
            ..Settings::default()
        }));
        let model_status = AtomicU8::new(ModelStatus::Ready.atomic());
        let mut idle_since = Some(Instant::now() - Duration::from_secs(60));

        assert!(matches!(
            receive_command(
                &receiver,
                &mut process,
                &child,
                &model_status,
                &settings,
                &mut idle_since,
                &AtomicU64::new(0)
            ),
            Some(CommandMessage::Shutdown)
        ));
        assert!(process.is_none());
        assert!(child.lock().unwrap().is_none());
        assert!(idle_since.is_none());
        assert_eq!(
            ModelStatus::from_atomic(model_status.load(Ordering::SeqCst)),
            ModelStatus::Unloaded
        );
    }
    #[cfg(unix)]
    #[test]
    fn keep_loaded_preserves_owned_child() {
        let mut spawned = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut process = Some(Process {
            stdin: spawned.stdin.take().unwrap(),
            stdout: BufReader::new(spawned.stdout.take().unwrap()),
        });
        let child = Arc::new(Mutex::new(Some(spawned)));
        let settings = Arc::new(Mutex::new(Settings {
            unload_seconds: None,
            ..Settings::default()
        }));
        let model_status = AtomicU8::new(ModelStatus::Ready.atomic());
        let (sender, receiver) = mpsc::sync_channel(1);
        sender.send(CommandMessage::Shutdown).unwrap();
        let mut idle_since = Some(Instant::now() - Duration::from_secs(7200));
        assert!(matches!(
            receive_command(
                &receiver,
                &mut process,
                &child,
                &model_status,
                &settings,
                &mut idle_since,
                &AtomicU64::new(0)
            ),
            Some(CommandMessage::Shutdown)
        ));
        assert!(process.is_some());
        close_process(&mut process, &child, &model_status);
    }
    #[cfg(unix)]
    #[test]
    fn remote_idle_connection_is_refreshed_with_current_generation() {
        let mut spawned = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut process = Some(Process {
            stdin: spawned.stdin.take().unwrap(),
            stdout: BufReader::new(spawned.stdout.take().unwrap()),
        });
        let child = Arc::new(Mutex::new(Some(spawned)));
        let settings = Arc::new(Mutex::new(Settings {
            provider: "inworld".into(),
            ..Settings::default()
        }));
        let status = AtomicU8::new(ModelStatus::Ready.atomic());
        let generation = AtomicU64::new(7);
        let (_sender, receiver) = mpsc::sync_channel(1);
        let mut idle_since = Some(Instant::now() - Duration::from_secs(480));
        assert!(matches!(
            receive_command(
                &receiver,
                &mut process,
                &child,
                &status,
                &settings,
                &mut idle_since,
                &generation
            ),
            Some(CommandMessage::Preload(7))
        ));
        assert!(process.is_none());
        assert!(child.lock().unwrap().is_none());
    }
    #[cfg(unix)]
    #[test]
    fn interrupt_keeps_ready_idle_voice_process_and_invalidates_queued_speech() {
        let state = state();
        let module = TtsModule::default();
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        module.start(&state).unwrap();
        let controller = module.controller().unwrap();
        let child = Command::new("/bin/sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        *controller.child.lock().unwrap() = Some(child);
        controller
            .model_status
            .store(ModelStatus::Ready.atomic(), Ordering::SeqCst);
        let generation = controller.generation.load(Ordering::SeqCst);
        controller.interrupt().unwrap();
        assert_eq!(controller.generation.load(Ordering::SeqCst), generation + 1);
        assert_eq!(controller.model_status(), ModelStatus::Ready);
        assert_eq!(
            controller.child.lock().unwrap().as_ref().map(Child::id),
            Some(pid)
        );
        module.stop(&state).unwrap();
    }

    #[test]
    fn activity_reservation_rejects_a_generation_interrupted_before_start() {
        let child = Arc::new(Mutex::new(None));
        let active = Arc::new(AtomicBool::new(false));
        let generation = AtomicU64::new(4);
        assert!(ActivityGuard::begin(&child, &active, &generation, 3).is_none());
        assert!(!active.load(Ordering::SeqCst));
        let activity = ActivityGuard::begin(&child, &active, &generation, 4).unwrap();
        assert!(active.load(Ordering::SeqCst));
        drop(activity);
        assert!(!active.load(Ordering::SeqCst));
    }
    #[cfg(unix)]
    #[test]
    fn interrupt_stops_only_its_owned_child() {
        let state = state();
        let module = TtsModule::default();
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        module.start(&state).unwrap();
        let controller = module.controller().unwrap();
        *controller.child.lock().unwrap() =
            Some(Command::new("/bin/sleep").arg("30").spawn().unwrap());
        controller.active.store(true, Ordering::SeqCst);
        controller.interrupt().unwrap();
        assert!(controller.child.lock().unwrap().is_none());
        module.stop(&state).unwrap();
    }
    #[test]
    #[ignore = "reproduce audio por el dispositivo de salida y necesita el modelo Kokoro local"]
    fn real_kokoro_worker_plays_preview() {
        let state = state();
        let module = TtsModule::default();
        state
            .db
            .migrate(module.name(), module.migrations())
            .unwrap();
        module.start(&state).unwrap();
        let controller = module.controller().unwrap();
        let id = controller.preview(Settings::default()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(event) = controller.poll().into_iter().next() {
                if matches!(event, Event::Started(_)) {
                    continue;
                }
                assert!(
                    matches!(event, Event::Finished(finished) if finished == id),
                    "{event:?}"
                );
                break;
            }
            assert!(Instant::now() < deadline, "Kokoro no respondió");
            std::thread::sleep(Duration::from_millis(25));
        }
        module.stop(&state).unwrap();
    }
}
