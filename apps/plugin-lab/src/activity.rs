use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{self, BufRead, Read},
    sync::{Arc, Mutex},
    time::Instant,
};

const MAX_ENTRIES: usize = 240;
const MAX_EVENT_BYTES: u64 = 1024 * 1024;
type Observer = Arc<dyn Fn(&str, &str, Option<&str>) + Send + Sync>;

#[derive(Clone, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub seconds: u64,
    pub source: String,
    pub message: String,
    #[serde(skip)]
    transient: bool,
}

#[derive(Clone)]
pub struct ActivityLog {
    start: Instant,
    entries: Arc<Mutex<VecDeque<ActivityEntry>>>,
    observer: Option<Observer>,
}

impl Default for ActivityLog {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            entries: Arc::new(Mutex::new(VecDeque::new())),
            observer: None,
        }
    }
}

impl ActivityLog {
    pub fn with_observer(
        observer: impl Fn(&str, &str, Option<&str>) + Send + Sync + 'static,
    ) -> Self {
        Self {
            observer: Some(Arc::new(observer)),
            ..Self::default()
        }
    }

    pub(crate) fn child(&self) -> Self {
        Self {
            observer: self.observer.clone(),
            ..Self::default()
        }
    }

    pub fn snapshot(&self) -> Vec<ActivityEntry> {
        self.entries
            .lock()
            .map_or_else(|_| Vec::new(), |entries| entries.iter().cloned().collect())
    }

    pub fn elapsed_seconds(&self) -> u64 {
        self.start.elapsed().as_secs()
    }

    pub(crate) fn record(&self, source: &str, message: impl Into<String>) {
        self.push(source, message.into(), false);
    }

    pub(crate) fn operational(&self, source: &str, message: impl Into<String>) {
        let message = message.into();
        self.observe(source, &message);
        self.record(source, message);
    }

    pub(crate) fn observe(&self, source: &str, message: &str) {
        if let Some(observer) = &self.observer {
            observer(source, message, None);
        }
    }

    pub(crate) fn detail(&self, source: &str, message: &str, text: &str) {
        if let Some(observer) = &self.observer {
            observer(source, message, Some(text));
        }
    }

    pub(crate) fn report(&self, source: &str, message: String) {
        self.push(source, message, true);
    }

    pub(crate) fn stored(&self) -> Vec<ActivityEntry> {
        self.snapshot()
            .into_iter()
            .filter(|entry| !entry.transient)
            .collect()
    }

    fn push(&self, source: &str, message: String, transient: bool) {
        if let Ok(mut entries) = self.entries.lock() {
            if entries.len() == MAX_ENTRIES {
                entries.pop_front();
            }
            entries.push_back(ActivityEntry {
                seconds: self.elapsed_seconds(),
                source: source.into(),
                message,
                transient,
            });
        }
    }

    pub(crate) fn read_codex(&self, mut reader: impl BufRead) -> io::Result<()> {
        let mut line = Vec::new();
        loop {
            line.clear();
            if (&mut reader)
                .take(MAX_EVENT_BYTES + 1)
                .read_until(b'\n', &mut line)?
                == 0
            {
                return Ok(());
            }
            if line.len() as u64 > MAX_EVENT_BYTES {
                if line.last() != Some(&b'\n') {
                    reader.skip_until(b'\n')?;
                }
                continue;
            }
            if let Ok(event) = serde_json::from_slice(&line) {
                self.codex_event(&event);
            }
        }
    }

    fn codex_event(&self, event: &Value) {
        match event["type"].as_str() {
            Some("thread.started") => self.operational("Codex", "Abrió una sesión efímera"),
            Some("turn.started") => self.operational("Codex", "Empezó a trabajar en la solicitud"),
            Some("turn.completed") => self.operational("Codex", "Terminó el turno"),
            Some("turn.failed") => self.operational("Codex", "El turno falló"),
            Some("error") => self.operational("Codex", "El CLI notificó un problema"),
            Some("item.updated") if event["item"]["type"] == "todo_list" => {
                self.operational("Codex", "Actualizó su plan");
            }
            Some("item.completed") if event["item"]["type"] == "agent_message" => {
                if let Some(text) = event["item"]["text"].as_str() {
                    let excerpt = text.split("```").next().unwrap_or_default().trim();
                    if !excerpt.is_empty() && !excerpt.starts_with(['{', '[']) {
                        self.detail("Codex", "Mensaje de Codex", excerpt);
                        let text = excerpt
                            .chars()
                            .filter(|c| !c.is_control() || *c == '\n')
                            .take(600)
                            .collect();
                        self.push("Codex", text, true);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_public_messages_but_only_keeps_operational_events() -> io::Result<()> {
        let observed = Arc::new(Mutex::new(Vec::new()));
        let events = observed.clone();
        let log = ActivityLog::with_observer(move |_, message, detail| {
            events
                .lock()
                .unwrap()
                .push((message.to_owned(), detail.map(str::to_owned)))
        });
        let input = br#"{"type":"thread.started","thread_id":"sesion_privada"}
{"type":"item.completed","item":{"type":"reasoning","text":"razonamiento privado"}}
{"type":"item.completed","item":{"type":"agent_message","text":"Voy a comprobar la bandeja."}}
{"type":"item.completed","item":{"type":"agent_message","text":"{\"functions\":[]}"}}
{"type":"turn.completed"}
"#;
        log.read_codex(input.as_slice())?;
        assert_eq!(
            log.snapshot()
                .iter()
                .map(|entry| entry.message.as_str())
                .collect::<Vec<_>>(),
            [
                "Abrió una sesión efímera",
                "Voy a comprobar la bandeja.",
                "Terminó el turno"
            ]
        );
        assert_eq!(log.stored().len(), 2);
        assert_eq!(
            *observed.lock().unwrap(),
            [
                ("Abrió una sesión efímera".into(), None),
                (
                    "Mensaje de Codex".into(),
                    Some("Voy a comprobar la bandeja.".into())
                ),
                ("Terminó el turno".into(), None)
            ]
        );
        Ok(())
    }
}
