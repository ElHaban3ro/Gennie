//! Diario temporal de actividad operativa, separado por perfil y ejecución.
use serde::Serialize;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

const RECENT_RUNS: usize = 6;
const EVENT_LIMIT: usize = 160;
const DETAIL_LIMIT: usize = 16_000;

#[derive(Clone, Default)]
pub struct Traces(Arc<Registry>);

#[derive(Default)]
struct Registry {
    next: AtomicU64,
    employees: Mutex<BTreeMap<String, VecDeque<TraceWriter>>>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Running,
    Completed,
    Blocked,
    Failed,
    Interrupted,
}

#[derive(Clone, Serialize)]
struct Event {
    sequence: u64,
    elapsed_ms: u64,
    source: String,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<EventDetail>,
}

#[derive(Clone, Serialize)]
struct EventDetail {
    text: String,
    truncated: bool,
}

#[derive(Serialize)]
pub struct Snapshot {
    id: u64,
    operation: &'static str,
    status: Status,
    elapsed_ms: u64,
    omitted: u64,
    events: Vec<Event>,
}

struct Run {
    id: u64,
    operation: &'static str,
    started: Instant,
    finished_ms: Option<u64>,
    status: Status,
    sequence: u64,
    events: VecDeque<Event>,
}

pub struct TraceRun(TraceWriter);

#[derive(Clone)]
pub struct TraceWriter(Arc<Mutex<Run>>);

impl Traces {
    pub fn start(&self, employee: &str, operation: &'static str) -> TraceRun {
        let writer = TraceWriter(Arc::new(Mutex::new(Run {
            id: self.0.next.fetch_add(1, Ordering::Relaxed) + 1,
            operation,
            started: Instant::now(),
            finished_ms: None,
            status: Status::Running,
            sequence: 0,
            events: VecDeque::new(),
        })));
        if let Ok(mut employees) = self.0.employees.lock() {
            let runs = employees.entry(employee.to_owned()).or_default();
            while runs.len() >= RECENT_RUNS {
                let Some(index) = runs
                    .iter()
                    .position(|run| run.0.lock().is_ok_and(|run| run.finished_ms.is_some()))
                else {
                    break;
                };
                runs.remove(index);
            }
            runs.push_back(writer.clone());
        }
        TraceRun(writer)
    }

    pub fn for_employee(&self, employee: &str) -> Vec<Snapshot> {
        let runs = self
            .0
            .employees
            .lock()
            .ok()
            .and_then(|employees| employees.get(employee).cloned())
            .unwrap_or_default();
        runs.iter()
            .rev()
            .filter_map(|writer| {
                writer.0.lock().ok().map(|run| Snapshot {
                    id: run.id,
                    operation: run.operation,
                    status: run.status,
                    elapsed_ms: run.elapsed_ms(),
                    omitted: run.sequence.saturating_sub(run.events.len() as u64),
                    events: run.events.iter().cloned().collect(),
                })
            })
            .collect()
    }

    pub fn running_employees(&self) -> Vec<String> {
        let Ok(employees) = self.0.employees.lock() else {
            return Vec::new();
        };
        employees
            .iter()
            .filter(|(_, runs)| {
                runs.iter()
                    .any(|writer| writer.0.lock().is_ok_and(|run| run.finished_ms.is_none()))
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    pub fn forget(&self, employee: &str) {
        if let Ok(mut employees) = self.0.employees.lock() {
            employees.remove(employee);
        }
    }
}

impl TraceRun {
    pub fn writer(&self) -> TraceWriter {
        self.0.clone()
    }

    pub fn event(&self, source: &str, message: &str) {
        self.0.event(source, message);
    }

    pub fn detail(&self, source: &str, message: &str, text: &str) {
        self.0.detail(source, message, text);
    }

    pub fn finish(self, status: Status, message: &str) {
        self.0.finish(status, message);
    }
}

impl Drop for TraceRun {
    fn drop(&mut self) {
        self.0
            .finish(Status::Interrupted, "La operación se interrumpió");
    }
}

impl TraceWriter {
    pub fn event(&self, source: &str, message: &str) {
        self.push(source, message, None);
    }

    /// Recibe textos de trabajo destinados al usuario. No recibe contexto privado del proveedor.
    pub fn detail(&self, source: &str, message: &str, text: &str) {
        let mut chars = text
            .chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'));
        let text = chars.by_ref().take(DETAIL_LIMIT).collect::<String>();
        let detail = (!text.trim().is_empty()).then(|| EventDetail {
            text,
            truncated: chars.next().is_some(),
        });
        self.push(source, message, detail);
    }

    fn push(&self, source: &str, message: &str, detail: Option<EventDetail>) {
        if let Ok(mut run) = self.0.lock()
            && run.finished_ms.is_none()
        {
            run.push(source, message, detail);
        }
    }

    fn finish(&self, status: Status, message: &str) {
        if let Ok(mut run) = self.0.lock()
            && run.finished_ms.is_none()
        {
            run.push("Gennie", message, None);
            run.status = status;
            run.finished_ms = Some(run.elapsed_ms());
        }
    }
}

impl Run {
    fn elapsed_ms(&self) -> u64 {
        self.finished_ms.unwrap_or_else(|| {
            self.started
                .elapsed()
                .as_millis()
                .try_into()
                .unwrap_or(u64::MAX)
        })
    }

    fn push(&mut self, source: &str, message: &str, detail: Option<EventDetail>) {
        self.sequence += 1;
        if self.events.len() == EVENT_LIMIT {
            self.events.pop_front();
        }
        self.events.push_back(Event {
            sequence: self.sequence,
            elapsed_ms: self.elapsed_ms(),
            source: source
                .chars()
                .filter(|c| !c.is_control())
                .take(60)
                .collect(),
            message: message
                .chars()
                .filter(|c| !c.is_control())
                .take(300)
                .collect(),
            detail,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_events_stay_with_their_employee_and_stop_at_completion() {
        let traces = Traces::default();
        let ca2web = traces.start("ca2web", "Construcción");
        let assistant = traces.start("gennie", "Conversación");
        assert_eq!(traces.running_employees(), ["ca2web", "gennie"]);
        let writer = ca2web.writer();
        writer.event("Navegador", "Navegó");
        let [live] = traces.for_employee("ca2web").try_into().ok().unwrap();
        assert!(matches!(live.status, Status::Running));
        assert_eq!(live.events[0].message, "Navegó");
        assert!(traces.for_employee("gennie")[0].events.is_empty());
        writer.detail("Ca2Web", "Encargo recibido", "Primera línea\nSegunda línea");
        ca2web.finish(Status::Completed, "Plugin guardado");
        assert_eq!(traces.running_employees(), ["gennie"]);
        writer.event("Codex", "Evento tardío");
        let saved = traces.for_employee("ca2web").pop().unwrap();
        assert!(matches!(saved.status, Status::Completed));
        assert_eq!(saved.events.len(), 3);
        assert_eq!(
            saved.events[1].detail.as_ref().unwrap().text,
            "Primera línea\nSegunda línea"
        );
        assert!(!saved.events[1].detail.as_ref().unwrap().truncated);
        drop(assistant);
        assert!(traces.running_employees().is_empty());
        assert!(matches!(
            traces.for_employee("gennie")[0].status,
            Status::Interrupted
        ));
    }
}
