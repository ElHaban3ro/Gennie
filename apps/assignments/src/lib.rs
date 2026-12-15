//! Planes y propuestas revisables; ejecución local explícita y resultados por el bot mediante adaptadores de bootstrap.
pub mod execution;
mod follow_up;
mod method;
pub mod monitoring;
pub mod proposals;
pub mod schedule;
pub use method::{Authorization, Method, Route, resolve as resolve_method};
pub type PluginCatalogue = Arc<dyn Fn(&[String]) -> Result<Vec<serde_json::Value>> + Send + Sync>;
mod tools;
pub use follow_up::FollowUpPolicy;
use gennie_core::{AppModule, AppState, Migration, Result};
use gennie_db::{Database, params};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
pub use tools::{tools, tools_with_execution_receipts, tools_with_origin};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    OneTime,
    Recurring,
    Goal,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    Normal,
    High,
    Critical,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Active,
    Paused,
    Completed,
    Cancelled,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AppKind {
    Desktop,
    Web,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Application {
    pub name: String,
    #[serde(alias = "type")]
    pub kind: AppKind,
    pub url: Option<String>,
    #[serde(default)]
    pub plugin_available: bool,
    #[serde(default = "yes")]
    pub manual_required: bool,
}
fn yes() -> bool {
    true
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Frequency {
    Daily,
    Weekly,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Recurrence {
    pub frequency: Frequency,
    pub local_time: String,
    /// ISO: lunes=1, domingo=7. Vacío para frecuencia diaria.
    #[serde(default)]
    pub weekdays: Vec<u8>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Preparation {
    pub interval_minutes: Option<u32>,
    pub rationale: Option<String>,
    #[serde(default)]
    pub steps: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub title: String,
    pub description: String,
    pub context: Option<String>,
    pub reason: Option<String>,
    pub kind: Kind,
    pub priority: Priority,
    pub status: Status,
    /// Zona IANA para recurrencias; instantes puntuales siempre ISO 8601 UTC.
    pub timezone: String,
    pub notify_at: Option<String>,
    pub recurrence: Option<Recurrence>,
    #[serde(default)]
    pub preparation: Preparation,
    #[serde(default)]
    pub applications: Vec<Application>,
    // Ausente en registros anteriores; no cambia su representación canónica/idempotencia.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follow_up: Option<FollowUpPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<Method>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization: Option<Authorization>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitoring: Option<monitoring::Monitoring>,
}

impl Document {
    fn retains_monitoring_reference(&self, updated: &Self) -> bool {
        let mut original = self.clone();
        let mut updated = updated.clone();
        for document in [&mut original, &mut updated] {
            let Some(plan) = &mut document.monitoring else {
                return false;
            };
            document.preparation.interval_minutes = None;
            document.preparation.rationale = None;
            plan._legacy_inference_budget = None;
            plan.template_style = None;
            for condition in &mut plan.conditions {
                match condition {
                    monitoring::Condition::RelevantItem { criteria, .. }
                    | monitoring::Condition::ImportantMessage { criteria, .. } => criteria.clear(),
                    _ => {}
                }
            }
        }
        original == updated
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct Record {
    pub method_resolution: Option<serde_json::Value>,
    pub id: i64,
    pub instance_id: String,
    pub revision: u32,
    pub document: Document,
    pub created_at: String,
    pub updated_at: String,
}
#[derive(Default)]
pub struct AssignmentsModule;
impl AppModule for AssignmentsModule {
    fn name(&self) -> &'static str {
        "assignments"
    }
    fn migration_namespace(&self) -> &'static str {
        // Conserva checksums y fechas de las instalaciones previas al cambio de nombre.
        "events"
    }
    fn migrations(&self) -> &'static [Migration] {
        &[
            Migration {
                version: 1,
                sql: include_str!("../migrations/0001_events.sql"),
            },
            Migration {
                version: 2,
                sql: include_str!("../migrations/0002_assignments.sql"),
            },
            Migration {
                version: 3,
                sql: include_str!("../migrations/0003_active_status.sql"),
            },
            Migration {
                version: 4,
                sql: include_str!("../migrations/0004_instance_identity.sql"),
            },
            Migration {
                version: 5,
                sql: include_str!("../migrations/0005_proposals.sql"),
            },
            Migration {
                version: 6,
                sql: include_str!("../migrations/0006_execution.sql"),
            },
            Migration {
                version: 7,
                sql: include_str!("../migrations/0007_execution_notices.sql"),
            },
            Migration {
                version: 8,
                sql: include_str!("../migrations/0008_review_refinements.sql"),
            },
            Migration {
                version: 9,
                sql: include_str!("../migrations/0009_review_archives.sql"),
            },
            Migration {
                version: 10,
                sql: include_str!("../migrations/0010_chat_review_requests.sql"),
            },
            Migration {
                version: 11,
                sql: include_str!("../migrations/0011_monitoring.sql"),
            },
            Migration {
                version: 12,
                sql: include_str!("../migrations/0012_monitoring_deadlines.sql"),
            },
            Migration {
                version: 13,
                sql: include_str!("../migrations/0013_monitoring_local_facts.sql"),
            },
            Migration {
                version: 14,
                sql: include_str!("../migrations/0014_monitoring_notices.sql"),
            },
            Migration {
                version: 15,
                sql: include_str!("../migrations/0015_monitoring_decision_activity.sql"),
            },
            Migration {
                version: 16,
                sql: include_str!("../migrations/0016_monitoring_inference.sql"),
            },
            Migration {
                version: 17,
                sql: include_str!("../migrations/0017_monitoring_actions.sql"),
            },
            Migration {
                version: 18,
                sql: include_str!("../migrations/0018_monitoring_deadline_notice.sql"),
            },
            Migration {
                version: 19,
                sql: include_str!("../migrations/0019_monitoring_all_day_due.sql"),
            },
            Migration {
                version: 20,
                sql: include_str!("../migrations/0020_monitoring_deadline_drafts.sql"),
            },
            Migration {
                version: 21,
                sql: include_str!("../migrations/0021_monitoring_report.sql"),
            },
        ]
    }
    fn start(&self, state: &AppState) -> Result<()> {
        Store::new(state.db.clone()).recover_reviews()
    }
    fn stop(&self, _: &AppState) -> Result<()> {
        Ok(())
    }
}
#[derive(Clone)]
pub struct Store {
    catalogue: Option<PluginCatalogue>,
    db: Database,
    revision: Arc<AtomicU64>,
}
impl Store {
    pub fn new(db: Database) -> Self {
        Self {
            catalogue: None,
            db,
            revision: Arc::new(AtomicU64::new(0)),
        }
    }
    pub fn with_catalogue(mut self, catalogue: PluginCatalogue) -> Self {
        self.catalogue = Some(catalogue);
        self
    }
    fn resolve(&self, mut records: Vec<Record>) -> Vec<Record> {
        if records.iter().any(|r| r.document.method.is_some()) {
            let catalogue = self
                .catalogue
                .as_ref()
                .map(|f| {
                    let ids = records
                        .iter()
                        .filter_map(|r| r.document.method.as_ref().map(|m| m.plugin_id.clone()))
                        .collect::<std::collections::BTreeSet<_>>()
                        .into_iter()
                        .collect::<Vec<_>>();
                    f(&ids)
                })
                .unwrap_or_else(|| Err("Catálogo no disponible".into()));
            for record in &mut records {
                record.method_resolution = match &catalogue {
                    Ok(catalogue) => resolve_method(&record.document, catalogue),
                    Err(_) if record.document.method.is_some() => Some(
                        serde_json::json!({"status":"catalogue_unavailable","execution_enabled":false}),
                    ),
                    Err(_) => None,
                };
            }
        }
        records
    }
    pub fn clock_context(&self) -> Result<serde_json::Value> {
        self.db.with_connection(|c| {
            let now: String =
                c.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ','now')", [], |r| {
                    r.get(0)
                })?;
            Ok(serde_json::json!({"now_utc":now,"timezone":system_timezone()}))
        })
    }
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }
    pub fn create(&self, request_key: &str, document: Document) -> Result<Record> {
        self.create_guarded(request_key, document, None)
    }
    pub(crate) fn create_guarded(
        &self,
        request_key: &str,
        mut document: Document,
        origin: Option<&proposals::Origin>,
    ) -> Result<Record> {
        text(request_key, 120, "Identificador de petición")?;
        self.validate(&mut document)?;
        if origin.is_some() {
            monitoring::actions::require_user_approval(&document, None)?;
        }
        let encoded = serde_json::to_string(&document)?;
        let record = self.db.with_connection(|c| {
            let tx = c.transaction()?;
            if let Some(origin)=origin {proposals::guard_mutation(&tx,origin)?;}
            let existing = {
                let mut statement = tx.prepare("SELECT id,document FROM assignments WHERE request_key=?1")?;
                let mut rows = statement.query([request_key])?;
                rows.next()?.map(|r| Ok::<_,gennie_db::Error>((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).transpose()?
            };
            let id = if let Some((id,saved)) = existing {
                if saved != encoded { return Err("La petición ya existe con otros datos; consulta el encargo antes de editarlo".into()); }
                id
            } else {
                tx.execute("INSERT INTO assignments(request_key,document,instance_id) VALUES(?1,?2,lower(hex(randomblob(16))))", params![request_key,encoded])?;
                tx.last_insert_rowid()
            };
            let record = read(&tx, id)?;
            tx.commit()?;
            Ok(record)
        })?;
        self.revision.fetch_add(1, Ordering::Release);
        Ok(self.resolve(vec![record]).remove(0))
    }
    pub fn update(&self, id: i64, revision: u32, document: Document) -> Result<Record> {
        self.update_guarded(id, revision, document, None)
    }
    pub(crate) fn update_guarded(
        &self,
        id: i64,
        revision: u32,
        mut document: Document,
        origin: Option<&proposals::Origin>,
    ) -> Result<Record> {
        self.validate(&mut document)?;
        let record = self.db.with_connection(|c| {
            let tx = c.transaction()?;
            if let Some(origin)=origin {proposals::guard_mutation(&tx,origin)?;}
            let previous = read(&tx, id)?;
            if origin.is_some() {
                monitoring::actions::require_user_approval(&document,Some(&previous.document))?;
                if let Some(plan)=&document.monitoring { plan.validate_provider_change(previous.document.monitoring.as_ref())?; }
            }
            let changed = tx.execute("UPDATE assignments SET document=?1,revision=revision+1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?2 AND revision=?3",params![serde_json::to_string(&document)?,id,revision])?;
            if changed != 1 { return Err("El encargo cambió o no existe. Vuelve a consultarlo antes de guardar".into()); }
            if previous.document.monitoring.is_some() {
                let reset = !previous.document.retains_monitoring_reference(&document);
                monitoring::work::cancel_pending(&tx, &previous.instance_id, reset)?;
            }
            let record = read(&tx, id)?;
            tx.commit()?;
            Ok(record)
        })?;
        self.revision.fetch_add(1, Ordering::Release);
        Ok(self.resolve(vec![record]).remove(0))
    }
    pub fn delete(&self, id: i64, revision: u32) -> Result<()> {
        self.db.with_connection(|c| {
            let tx = c.transaction()?;
            let previous = read(&tx, id)?;
            let changed = tx.execute(
                "DELETE FROM assignments WHERE id=?1 AND revision=?2",
                params![id, revision],
            )?;
            if changed != 1 {
                return Err(
                    "El encargo cambió o no existe. Vuelve a consultarlo antes de eliminarlo"
                        .into(),
                );
            }
            if previous.document.monitoring.is_some() {
                monitoring::work::cancel_pending(&tx, &previous.instance_id, true)?;
            }
            tx.commit()?;
            Ok(())
        })?;
        self.revision.fetch_add(1, Ordering::Release);
        Ok(())
    }
    pub fn get(&self, id: i64) -> Result<Record> {
        let record = self.db.with_connection(|c| read(c, id))?;
        Ok(self.resolve(vec![record]).remove(0))
    }
    pub fn list(&self, offset: u32, limit: u32) -> Result<Vec<Record>> {
        Ok(self.resolve(self.list_unresolved(offset, limit)?))
    }
    /// Lectura sin consultar el navegador para trabajos en segundo plano.
    pub fn list_unresolved(&self, offset: u32, limit: u32) -> Result<Vec<Record>> {
        if !(1..=100).contains(&limit) {
            return Err("Límite entre 1 y 100".into());
        }
        let records = self.db.with_connection(|c| {
            let mut q = c.prepare(
                "SELECT id FROM assignments ORDER BY updated_at DESC,id DESC LIMIT ?1 OFFSET ?2",
            )?;
            let ids = q
                .query_map(params![limit, offset], |r| r.get::<_, i64>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            ids.into_iter().map(|id| read(c, id)).collect()
        })?;
        Ok(records)
    }
    fn validate(&self, d: &mut Document) -> Result<()> {
        method::validate(d)?;
        text(&d.title, 200, "Título")?;
        if d.title.chars().any(char::is_control) {
            return Err("El título debe ocupar una sola línea".into());
        }
        text(&d.description, 4000, "Descripción")?;
        for (value, name) in [
            (&d.context, "Contexto"),
            (&d.reason, "Motivo"),
            (&d.preparation.rationale, "Razón de la preparación"),
        ] {
            if let Some(value) = value {
                text(value, 2000, name)?;
            }
        }
        let zone = std::path::Path::new(&d.timezone);
        if d.timezone.len() > 100
            || !zone
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            || d.timezone.is_empty()
            || !std::path::Path::new("/usr/share/zoneinfo")
                .join(zone)
                .is_file()
        {
            return Err(
                "Selecciona una zona horaria IANA válida, por ejemplo America/Bogota".into(),
            );
        }
        {
            use std::io::Read;
            let mut header = [0u8; 4];
            std::fs::File::open(std::path::Path::new("/usr/share/zoneinfo").join(zone))?
                .read_exact(&mut header)?;
            if &header != b"TZif" {
                return Err("La zona horaria no contiene reglas IANA válidas".into());
            }
        }
        if d.kind == Kind::Recurring && d.notify_at.is_some() {
            return Err("Un encargo recurrente usa recurrence para la hora local; elimina notify_at o usa null. No conviertas esa hora en una fecha UTC".into());
        }
        if let Some(at) = &d.notify_at {
            let valid = self.db.with_connection(|c| {
                Ok(c.query_row(
                    "SELECT length(?1)=20 AND strftime('%Y-%m-%dT%H:%M:%SZ',?1,'+0 seconds')=?1",
                    [at],
                    |r| r.get::<_, Option<bool>>(0),
                )?
                .unwrap_or(false))
            })?;
            if !valid {
                return Err("La fecha debe ser válida y UTC: AAAA-MM-DDTHH:MM:SSZ".into());
            }
        }
        match d.kind {
            Kind::OneTime if d.notify_at.is_none() || d.recurrence.is_some() => {
                return Err(
                    "Un encargo puntual necesita fecha de aviso y no admite recurrencia".into(),
                );
            }
            Kind::Recurring if d.recurrence.is_none() => {
                return Err(
                    "Un encargo recurrente necesita recurrence con frecuencia y hora local HH:mm"
                        .into(),
                );
            }
            Kind::Goal if d.recurrence.is_some() => return Err(
                "Un objetivo admite fecha límite opcional; usa preparación para definir revisiones"
                    .into(),
            ),
            _ => {}
        }
        if let Some(r) = &d.recurrence {
            let b = r.local_time.as_bytes();
            if b.len() != 5
                || b[2] != b':'
                || ![b[0], b[1], b[3], b[4]].iter().all(u8::is_ascii_digit)
                || &r.local_time[..2] > "23"
                || &r.local_time[3..] > "59"
            {
                return Err("La hora debe ser HH:mm (00:00–23:59)".into());
            }
            let days: std::collections::BTreeSet<_> = r.weekdays.iter().copied().collect();
            if days.len() != r.weekdays.len()
                || days.iter().any(|d| !(1..=7).contains(d))
                || (r.frequency == Frequency::Daily && !days.is_empty())
                || (r.frequency == Frequency::Weekly && days.is_empty())
            {
                return Err("La recurrencia semanal necesita días únicos entre 1 y 7; la diaria no admite días".into());
            }
        }
        if d.preparation
            .interval_minutes
            .is_some_and(|n| !(1..=525600).contains(&n))
        {
            return Err("El intervalo de preparación debe estar entre 1 minuto y un año".into());
        }
        if d.preparation.interval_minutes.is_some() && d.preparation.rationale.is_none() {
            return Err("Explica por qué elegiste ese intervalo de preparación".into());
        }
        if let Some(policy) = &d.follow_up {
            policy.validate(d.preparation.interval_minutes)?;
        }
        if let Some(plan) = &mut d.monitoring {
            plan.complete_task_plan()?;
        }
        if let Some(plan) = &d.monitoring {
            plan.validate(d)?;
        }
        if d.preparation.steps.len() > 30 || d.applications.len() > 20 {
            return Err("Demasiados pasos o aplicaciones".into());
        }
        for step in &d.preparation.steps {
            text(step, 1000, "Paso de preparación")?;
        }
        for app in &mut d.applications {
            text(&app.name, 200, "Aplicación")?;
            if let Some(url) = &app.url {
                text(url, 2000, "URL")?;
                if app.kind != AppKind::Web
                    || !(url.starts_with("https://") || url.starts_with("http://"))
                    || url.chars().any(char::is_whitespace)
                {
                    return Err(
                        "La URL debe pertenecer a una aplicación web y usar HTTP o HTTPS".into(),
                    );
                }
            }
            // Indicadores históricos: no prueban conexión; la evidencia vigente vive en method_resolution.
            app.plugin_available = false;
            app.manual_required = true;
        }
        if serde_json::to_vec(d)?.len() > 12000 {
            return Err("El encargo supera el tamaño máximo de 12 KB".into());
        }
        Ok(())
    }
}
fn text(value: &str, max: usize, label: &str) -> Result<()> {
    if value.trim().is_empty() || value.chars().count() > max || value.contains('\0') {
        return Err(format!("{label}: escribe entre 1 y {max} caracteres").into());
    }
    Ok(())
}
fn read(c: &gennie_db::SqliteConnection, id: i64) -> Result<Record> {
    let (id, revision, document, created_at, updated_at, instance_id) = c.query_row(
        "SELECT id,revision,document,created_at,updated_at,instance_id FROM assignments WHERE id=?1",
        [id],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get::<_, String>(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        },
    )?;
    Ok(Record {
        method_resolution: None,
        id,
        instance_id,
        revision,
        document: serde_json::from_str(&document)?,
        created_at,
        updated_at,
    })
}

#[cfg(test)]
mod tests;

/// Referencia local para el editor y el agente; sin crear procesos ni consultar la red.
pub fn system_timezone() -> String {
    std::fs::canonicalize("/etc/localtime")
        .ok()
        .and_then(|p| {
            p.to_str()
                .and_then(|p| p.split_once("/zoneinfo/").map(|(_, zone)| zone.to_owned()))
        })
        .unwrap_or_else(|| "UTC".into())
}
