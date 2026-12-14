//! Ejecución periódica explícita. El calendario no concede permisos ni repite efectos inciertos.
mod activity;
pub(crate) use activity::attach_escalation_receipts;
pub mod chat;
pub mod notices;
pub(crate) mod store;
pub(crate) mod templates;
mod tracking;
use crate::{
    Route, Status, Store,
    monitoring::{observations, work},
    proposals::{Baseline, Reference},
    schedule::{self, Calendar, DstPolicy, Trigger},
};
use gennie_core::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::{thread::JoinHandle, time::Duration};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Script {
        plugin_id: String,
        key: i64,
        function: String,
        revision: i64,
    },
    Web {
        plugin_id: String,
        function: String,
        revision: u64,
    },
    Mcp {
        server_id: String,
        tool: String,
        revision: i64,
    },
}
pub(crate) fn target_schema() -> Value {
    json!({"oneOf":[
        {"type":"object","description":"Función JavaScript guardada. Copia el target vigente de plugin_script_catalog.","properties":{"kind":{"const":"script"},"plugin_id":{"type":"string"},"key":{"type":"integer","minimum":1},"function":{"type":"string"},"revision":{"type":"integer","minimum":1}},"required":["kind","plugin_id","key","function","revision"],"additionalProperties":false},
        {"type":"object","properties":{"kind":{"const":"web"},"plugin_id":{"type":"string"},"function":{"type":"string"},"revision":{"type":"integer","minimum":1}},"required":["kind","plugin_id","function","revision"],"additionalProperties":false},
        {"type":"object","properties":{"kind":{"const":"mcp"},"server_id":{"type":"string"},"tool":{"type":"string"},"revision":{"type":"integer","minimum":1}},"required":["kind","server_id","tool","revision"],"additionalProperties":false}
    ]})
}
impl Target {
    pub fn plugin_id(&self) -> String {
        match self {
            Self::Script { plugin_id, .. } | Self::Web { plugin_id, .. } => plugin_id.clone(),
            Self::Mcp { server_id, .. } => format!("mcp:{server_id}"),
        }
    }
    pub fn function(&self) -> &str {
        match self {
            Self::Script { function, .. } | Self::Web { function, .. } => function,
            Self::Mcp { tool, .. } => tool,
        }
    }
    pub(crate) fn validate(&self) -> Result<()> {
        match self {
            Self::Script {
                plugin_id,
                key,
                function,
                revision,
            } if crate::method::identifier(plugin_id)
                && crate::method::identifier(function)
                && *key > 0
                && *revision > 0 =>
            {
                Ok(())
            }
            Self::Web {
                plugin_id,
                function,
                revision,
            } if crate::method::identifier(plugin_id)
                && crate::method::identifier(function)
                && *revision > 0 =>
            {
                Ok(())
            }
            Self::Mcp {
                server_id,
                tool,
                revision,
            } if crate::method::identifier(server_id)
                && !tool.is_empty()
                && tool.len() <= 256
                && !tool.chars().any(char::is_control)
                && *revision > 0 =>
            {
                Ok(())
            }
            _ => Err("Función o revisión de ejecución inválida".into()),
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Misfire {
    SkipMissed,
    RunLatest,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Configure {
    #[serde(default)]
    pub contextual_notice: bool,
    pub assignment: Reference,
    pub expected_policy_revision: u32,
    pub trigger: Trigger,
    pub dst: DstPolicy,
    pub target: Target,
    pub arguments: Value,
    pub misfire: Misfire,
    pub max_lateness_minutes: u32,
    pub until: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub delivery: Option<notices::Delivery>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Policy {
    #[serde(default)]
    pub contextual_notice: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    chat_follow_up: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<notices::Delivery>,
    pub assignment: Baseline,
    pub trigger: Trigger,
    pub calendar: Calendar,
    pub target: Target,
    pub arguments: Value,
    pub route: Route,
    pub misfire: Misfire,
    pub max_lateness_minutes: u32,
    pub until: Option<String>,
}
impl Policy {
    fn is_monitoring_report(&self) -> bool {
        self.trigger == Trigger::Delivery && self.assignment.document.monitoring.is_some()
    }

    fn contextual_follow_up(&self) -> bool {
        self.chat_follow_up
            && self.delivery.is_some()
            && self.assignment.document.follow_up.is_some()
            && self.trigger == Trigger::Preparation
    }

    fn inherits_contextual_notice(&self, previous: &Self) -> bool {
        let same_scope = self
            .assignment
            .document
            .follow_up
            .as_ref()
            .zip(previous.assignment.document.follow_up.as_ref())
            .is_some_and(|(current, saved)| current.scope == saved.scope);
        previous.contextual_notice
            && self.delivery == previous.delivery
            && self.target == previous.target
            && self.arguments == previous.arguments
            && self.route == previous.route
            && self.assignment.document.authorization == previous.assignment.document.authorization
            && same_scope
    }
}

/// Otra llamada ocupa la función y esta solicitud no llegó a enviarse.
#[derive(Debug)]
pub struct TargetBusy;
impl std::fmt::Display for TargetBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("La función del encargo sigue ocupada")
    }
}
impl std::error::Error for TargetBusy {}

/// El contrato o la autorización requieren una corrección antes de continuar.
#[derive(Debug)]
pub struct TargetBlocked(pub String);
impl std::fmt::Display for TargetBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TargetBlocked {}

pub struct SourceContract {
    pub route: Route,
    pub fields: Vec<String>,
    pub incremental: bool,
    pub complete_identity: Option<String>,
}

/// Preparar valida sin efectos; ejecutar usa exactamente el destino/revisión reservados.
pub trait Runtime: Send + Sync {
    fn guide_available(&self) -> Result<bool> {
        Ok(false)
    }
    fn notice_details(&self, _run_id: i64) -> Result<Option<Value>> {
        Ok(None)
    }
    fn escalation_receipts(
        &self,
        _event_ids: &[i64],
    ) -> Result<std::collections::BTreeMap<i64, Value>> {
        Ok(Default::default())
    }
    fn contextual_usage_totals(&self) -> Result<crate::monitoring::inference::UsageTotals> {
        Ok(crate::monitoring::inference::UsageTotals::default())
    }
    fn execution_available(&self) -> bool {
        true
    }
    fn validate_source(&self, _document: &crate::Document, _target: &Target) -> Result<()> {
        Ok(())
    }
    fn prepare(&self, target: &Target, arguments: &Value) -> Result<Route>;
    fn prepare_monitoring(&self, _target: &Target, _arguments: &Value) -> Result<SourceContract> {
        Err("La fuente no publica un contrato de lectura para seguimiento".into())
    }
    fn execute(&self, target: &Target, arguments: &Value) -> Result<Value>;
    /// Solo el adaptador puede acreditar que una nueva observación es repetible.
    fn recover_observation(
        &self,
        _target: &Target,
        _arguments: &Value,
        _attempt: Option<i64>,
    ) -> Result<bool> {
        Ok(false)
    }
    fn observe(
        &self,
        _target: &Target,
        _arguments: &Value,
        _plan: &crate::monitoring::Monitoring,
        _cursor: Option<&str>,
        _incremental: bool,
    ) -> Result<observations::Read> {
        Ok(observations::Read::Observed(observations::Batch {
            identity: observations::Identity::Approximate,
            coverage: observations::Coverage::Incomplete,
            version: None,
            rows: vec![],
        }))
    }
    fn monitoring_processor(&self) -> Option<Arc<dyn work::Processor>> {
        None
    }
    fn notice_origin(&self, _conversation: Option<i64>) -> Result<notices::Delivery> {
        Err("No hay un bot disponible para recibir resultados".into())
    }
    fn accept_notice(&self, _notice: &notices::Notice) -> Result<()> {
        Err("El bot no está disponible; el aviso sigue guardado".into())
    }
    fn legacy_template_receipt(&self, _notice: &notices::Notice) -> Result<bool> {
        Ok(false)
    }
    fn accept_notice_draft(&self, _notice: &notices::Notice) -> Result<bool> {
        Err("El bot no está disponible; el hallazgo sigue guardado".into())
    }
}
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
#[derive(Clone)]
pub struct Controller(Arc<Inner>);
struct Inner {
    store: Store,
    runtime: Arc<dyn Runtime>,
    clock: Clock,
    ingress: Mutex<bool>,
    stopping: AtomicBool,
    storage_failed: AtomicBool,
    runner_active: bool,
    wake: mpsc::SyncSender<()>,
    work_wake: Option<mpsc::SyncSender<()>>,
}
/// Reserva exclusiva del ejecutor, adquirida antes de iniciar servicios que comparten la base.
pub struct ExecutionLock {
    _file: std::fs::File,
}
impl ExecutionLock {
    pub fn acquire(path: &std::path::Path) -> Result<Self> {
        use std::{fs::TryLockError, os::unix::fs::OpenOptionsExt};
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|error| {
                format!(
                    "No se pudo abrir el bloqueo de ejecuciones ({}): {error}",
                    path.display()
                )
            })?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(TryLockError::WouldBlock) => Err(format!(
                "Otra instancia controla las ejecuciones de esta base ({}). Cierra la otra instancia de Gennie y vuelve a abrirlo.",
                path.display()
            ).into()),
            Err(TryLockError::Error(error)) => Err(format!(
                "No se pudo adquirir el bloqueo de ejecuciones ({}): {error}", path.display()
            ).into()),
        }
    }
}

pub struct Runner {
    controller: Controller,
    handle: Option<JoinHandle<()>>,
    execution_finished: mpsc::Receiver<()>,
    processing: Option<JoinHandle<()>>,
    _lock: ExecutionLock,
}
impl Runner {
    pub fn start(
        store: Store,
        runtime: Arc<dyn Runtime>,
        lock_path: &std::path::Path,
    ) -> Result<Self> {
        Self::start_locked(store, runtime, ExecutionLock::acquire(lock_path)?)
    }

    pub fn start_locked(
        store: Store,
        runtime: Arc<dyn Runtime>,
        lock: ExecutionLock,
    ) -> Result<Self> {
        Self::start_with_clock(
            store,
            runtime,
            lock,
            Arc::new(|| jiff::Timestamp::now().as_second()),
        )
    }

    fn start_with_clock(
        store: Store,
        runtime: Arc<dyn Runtime>,
        lock: ExecutionLock,
        clock: Clock,
    ) -> Result<Self> {
        let (wake, signal) = mpsc::sync_channel(1);
        let processor = runtime.monitoring_processor();
        let (work_wake, work_signal) = mpsc::sync_channel(1);
        let execution_available = runtime.execution_available();
        let controller = Controller(Arc::new(Inner {
            store,
            runtime,
            clock,
            ingress: Mutex::new(true),
            stopping: AtomicBool::new(false),
            storage_failed: AtomicBool::new(false),
            runner_active: execution_available,
            wake,
            work_wake: processor.as_ref().map(|_| work_wake),
        }));
        controller.0.store.recover_executions()?;
        controller.0.store.recover_monitoring_work()?;
        let processing = if let Some(processor) = processor {
            let worker = controller.clone();
            Some(
                std::thread::Builder::new()
                    .name("assignment-monitoring-work".into())
                    .spawn(move || {
                        while !worker.0.stopping.load(Ordering::Acquire) {
                            match worker.process_monitoring_work(processor.as_ref()) {
                                Ok(true) => continue,
                                Ok(false) => {
                                    let _ = work_signal.recv_timeout(Duration::from_secs(1));
                                }
                                Err(_) => {
                                    // El resultado pudo salir, pero no se confirmó. Recupera sin reenviar.
                                    let _ = worker.0.store.recover_monitoring_work();
                                    let _ = work_signal.recv_timeout(Duration::from_secs(1));
                                }
                            }
                        }
                    })?,
            )
        } else {
            None
        };
        let (execution_exit, execution_finished) = mpsc::channel::<()>();
        let worker = controller.clone();
        let handle = std::thread::Builder::new()
            .name("assignment-executions".into())
            .spawn(move || {
                // El receptor despierta al salir, incluso si termina por un fallo.
                let _execution_exit = execution_exit;
                let mut recovering = false;
                let mut next_recovery = std::time::Instant::now();
                while !worker.0.stopping.load(Ordering::Acquire) {
                    if recovering {
                        if worker.0.store.recover_executions().is_err() {
                            let _ = signal.recv_timeout(Duration::from_secs(1));
                            continue;
                        }
                        recovering = false;
                        worker.0.storage_failed.store(false, Ordering::Release);
                        worker.0.store.revision.fetch_add(1, Ordering::Release);
                    }
                    if worker.0.runner_active && std::time::Instant::now() >= next_recovery {
                        next_recovery = std::time::Instant::now() + Duration::from_secs(60);
                        if worker.recover_observations().is_err() {
                            eprintln!("event=observation_recovery_failed module=assignments");
                        }
                    }
                    let notice = worker.flush_notice();
                    match worker.step() {
                        Ok(true) => continue,
                        Err(_) => {
                            recovering = true;
                            worker.0.storage_failed.store(true, Ordering::Release);
                            worker.0.store.revision.fetch_add(1, Ordering::Release);
                            let _ = signal.recv_timeout(Duration::from_secs(1));
                            continue;
                        }
                        Ok(false) => {}
                    }
                    if matches!(notice, Ok(true)) {
                        continue;
                    }
                    let notice_pending = notice.is_err();
                    if !worker.0.runner_active {
                        if notice_pending {
                            let _ = signal.recv_timeout(Duration::from_secs(30));
                        } else if signal.recv().is_err() {
                            break;
                        }
                        continue;
                    }
                    let now = (worker.0.clock)();
                    match worker.0.store.next_execution(now) {
                        Ok(Some(at)) => {
                            let wait = at.saturating_sub(now).clamp(1, 60) as u64;
                            let _ = signal.recv_timeout(Duration::from_secs(wait));
                        }
                        Ok(None) if notice_pending => {
                            let _ = signal.recv_timeout(Duration::from_secs(30));
                        }
                        Ok(None) => {
                            let _ = signal.recv_timeout(Duration::from_secs(60));
                        }
                        Err(_) => {
                            let _ = signal.recv_timeout(Duration::from_secs(1));
                        }
                    }
                }
            });
        let mut runner = Self {
            controller,
            handle: None,
            execution_finished,
            processing,
            _lock: lock,
        };
        runner.handle = Some(handle?);
        Ok(runner)
    }
    pub fn controller(&self) -> Controller {
        self.controller.clone()
    }
    pub fn request_stop(&self) {
        self.controller.request_stop();
    }
    pub fn close_ingress(&self) -> Result<()> {
        self.request_stop();
        let mut accepting = self
            .controller
            .0
            .ingress
            .lock()
            .map_err(|_| "Entrada de ejecuciones inválida")?;
        *accepting = false;
        Ok(())
    }
    /// Da tiempo para confirmar el intento en curso con sus transportes todavía abiertos.
    pub fn wait_for_running_execution(&self, grace: Duration) -> bool {
        self.request_stop();
        !matches!(
            self.execution_finished.recv_timeout(grace),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    }

    /// Después de cerrar los transportes, unir los workers antes de cerrar SQLite.
    pub fn join(&mut self) -> Result<()> {
        let ingress = self.close_ingress();
        let executions = self.handle.take().map(JoinHandle::join).transpose();
        let processing = self.processing.take().map(JoinHandle::join).transpose();
        executions.map_err(|_| "El ejecutor terminó inesperadamente")?;
        processing.map_err(|_| "La cola de seguimiento terminó inesperadamente")?;
        ingress
    }
}
impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.join();
    }
}
impl Controller {
    pub fn view(store: Store, runtime: Arc<dyn Runtime>) -> Self {
        let (wake, _) = mpsc::sync_channel(1);
        Self(Arc::new(Inner {
            store,
            runtime,
            clock: Arc::new(|| jiff::Timestamp::now().as_second()),
            ingress: Mutex::new(true),
            stopping: AtomicBool::new(false),
            storage_failed: AtomicBool::new(false),
            runner_active: false,
            wake,
            work_wake: None,
        }))
    }
    pub fn request_stop(&self) {
        self.0.stopping.store(true, Ordering::Release);
        let _ = self.0.wake.try_send(());
        if let Some(wake) = &self.0.work_wake {
            let _ = wake.try_send(());
        }
    }
    pub fn close_ingress(&self) -> Result<()> {
        self.request_stop();
        *self
            .0
            .ingress
            .lock()
            .map_err(|_| "Entrada de ejecuciones inválida")? = false;
        Ok(())
    }
    fn accepting(&self) -> Result<std::sync::MutexGuard<'_, bool>> {
        if self.0.stopping.load(Ordering::Acquire) {
            return Err("El ejecutor se está cerrando".into());
        }
        let accepting = self
            .0
            .ingress
            .lock()
            .map_err(|_| "Entrada de ejecuciones inválida")?;
        if !*accepting || self.0.stopping.load(Ordering::Acquire) {
            return Err("El ejecutor se está cerrando".into());
        }
        Ok(accepting)
    }
    pub fn request(&self, value: Value) -> Result<Value> {
        let _accepting = self.accepting()?;
        #[derive(Deserialize)]
        #[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
        enum Request {
            NoticeOrigin,
            ProactivityActivity,
            List {
                assignment_id: i64,
            },
            Configure {
                configuration: Configure,
            },
            Pause {
                policy_id: String,
                expected_revision: u32,
            },
            RevokeGuide {
                policy_id: String,
                expected_revision: u32,
            },
            Runs {
                policy_id: String,
                before: Option<i64>,
            },
            RunDetails {
                run_id: i64,
            },
            Reconcile {
                run_id: i64,
                resolution: String,
            },
        }
        let result = match serde_json::from_value(value)? {
            Request::ProactivityActivity => return self.proactivity_activity(),
            Request::NoticeOrigin => {
                serde_json::to_value(self.0.runtime.notice_origin(None)?).map_err(Into::into)
            }
            Request::List { assignment_id } => self
                .0
                .store
                .execution_policies_at(assignment_id, (self.0.clock)())
                .map(|mut value| {
                    value["runner_active"] = json!(self.0.runner_active);
                    value["storage_failed"] = json!(self.0.storage_failed.load(Ordering::Acquire));
                    value
                }),
            Request::Configure { configuration } => self.configure(configuration),
            Request::Pause {
                policy_id,
                expected_revision,
            } => self.0.store.pause_execution(&policy_id, expected_revision),
            Request::RevokeGuide {
                policy_id,
                expected_revision,
            } => self.0.store.revoke_guide(&policy_id, expected_revision),
            Request::Runs { policy_id, before } => self.0.store.execution_runs(&policy_id, before),
            Request::RunDetails { run_id } => {
                let mut details = self.0.store.execution_run_details(run_id)?;
                details["notification"] =
                    serde_json::to_value(self.0.runtime.notice_details(run_id)?)?;
                if let Some(events) = details.get_mut("monitoring_events") {
                    attach_escalation_receipts(events, |ids| {
                        self.0.runtime.escalation_receipts(ids)
                    })?;
                }
                Ok(details)
            }
            Request::Reconcile { run_id, resolution } => {
                self.0.store.reconcile_execution(run_id, &resolution)
            }
        }?;
        let _ = self.0.wake.try_send(());
        Ok(result)
    }
    fn configure(&self, request: Configure) -> Result<Value> {
        self.configure_policy(request, false)
    }
    fn configure_from_chat(&self, request: Configure) -> Result<Value> {
        let _accepting = self.accepting()?;
        let result = self.configure_policy(request, true)?;
        let _ = self.0.wake.try_send(());
        Ok(result)
    }
    fn configure_policy(&self, mut request: Configure, from_chat: bool) -> Result<Value> {
        if request.enabled && !self.0.runner_active {
            return Err("Activa Plugins para habilitar el ejecutor periódico".into());
        }
        if request.enabled && self.0.storage_failed.load(Ordering::Acquire) {
            return Err(
                "El diario del ejecutor no está disponible para programar revisiones".into(),
            );
        }
        request.target.validate()?;
        if !request.arguments.is_object()
            || serde_json::to_vec(&request.arguments)?.len() > 60000
            || !(1..=1440).contains(&request.max_lateness_minutes)
        {
            return Err("Parámetros o tolerancia de retraso inválidos".into());
        }
        let now = (self.0.clock)();
        if request
            .until
            .as_deref()
            .map(schedule::epoch)
            .transpose()?
            .is_some_and(|at| at <= now)
        {
            return Err("El vencimiento debe ser futuro".into());
        }
        let record = self.0.store.execution_assignment(&request.assignment)?;
        let monitoring = record.document.monitoring.as_ref();
        if let Some(plan) = monitoring {
            plan.validate(&record.document)?;
            if request.contextual_notice
                || (request.trigger == Trigger::Delivery
                    && !plan
                        .options
                        .contains(&crate::monitoring::Outcome::DailyReport))
            {
                return Err(
                    "El seguimiento usa su propio permiso del Guía y necesita autorizar el informe para programar la entrega"
                        .into(),
                );
            }
            if request.arguments != plan.source.arguments {
                return Err(
                    "Los argumentos de la función no coinciden con el ámbito guardado".into(),
                );
            }
            let chat_destination = plan.destination == crate::monitoring::Destination::Chat;
            if from_chat && !chat_destination {
                request.delivery = None;
            }
            if request.delivery.is_some() != chat_destination {
                return Err(
                    "La entrega debe coincidir con el destino guardado del seguimiento".into(),
                );
            }
        }
        if request.contextual_notice {
            if request.trigger != Trigger::Preparation
                || request.delivery.is_none()
                || record.document.follow_up.is_none()
            {
                return Err("La valoración contextual necesita preparación interna, criterios de seguimiento y un chat autorizado".into());
            }
            if !self.0.runtime.guide_available()? {
                return Err("Configura y habilita la guía remota antes de autorizar valoraciones periódicas".into());
            }
        }
        if record.document.status != Status::Active {
            return Err("El encargo debe estar activo para configurar su ejecución".into());
        }
        let method = record
            .document
            .method
            .as_ref()
            .ok_or("Define primero el método del encargo")?;
        if method.plugin_id != request.target.plugin_id()
            || !method
                .functions
                .iter()
                .any(|f| f == request.target.function())
        {
            return Err("La función no pertenece al método acordado".into());
        }
        let authorization = record
            .document
            .authorization
            .as_ref()
            .ok_or("Falta el alcance autorizado del encargo")?;
        self.0
            .runtime
            .validate_source(&record.document, &request.target)?;
        if let Some(plan) = monitoring {
            for action in &plan.approved_actions {
                self.0
                    .runtime
                    .validate_source(&record.document, &action.target)?;
            }
        }
        let (route, _) = self.prepare_source(monitoring, &request.target, &request.arguments)?;
        if !authorization.allowed_routes.contains(&route) {
            return Err("La vía no está autorizada en el encargo".into());
        }
        let calendar =
            Calendar::from_document(&record.document, request.trigger, request.dst, now)?;
        let next = calendar
            .next_after(now)?
            .ok_or("No queda una ocurrencia futura para este horario")?;
        if request
            .until
            .as_deref()
            .map(schedule::epoch)
            .transpose()?
            .is_some_and(|at| next > at)
        {
            return Err("El horario queda después del vencimiento".into());
        }
        if let Some(destination) = &request.delivery {
            destination.validate()?;
            if !self.destination_is_current(destination)? {
                return Err("El chat de destino cambió; vuelve a abrir la configuración".into());
            }
        }
        let policy = Policy {
            contextual_notice: request.contextual_notice,
            chat_follow_up: monitoring.is_none()
                && from_chat
                && request.trigger == Trigger::Preparation
                && request.delivery.is_some()
                && record.document.follow_up.is_some(),
            delivery: request.delivery,
            assignment: record.into(),
            trigger: request.trigger,
            calendar,
            target: request.target,
            arguments: request.arguments,
            route,
            misfire: request.misfire,
            max_lateness_minutes: request.max_lateness_minutes,
            until: request
                .until
                .as_deref()
                .map(schedule::epoch)
                .transpose()?
                .map(schedule::utc)
                .transpose()?,
        };
        self.0.store.save_execution(
            policy,
            request.expected_policy_revision,
            request.enabled,
            next,
        )
    }
    fn destination_is_current(&self, destination: &notices::Delivery) -> Result<bool> {
        Ok(self
            .0
            .runtime
            .notice_origin(Some(destination.conversation_id))?
            == *destination)
    }
    fn recover_observations(&self) -> Result<()> {
        let now = (self.0.clock)();
        for recovery in self.0.store.observations_to_recover(now)? {
            if self.0.stopping.load(Ordering::Acquire) {
                break;
            }
            let policy = &recovery.policy;
            if policy.delivery.as_ref().is_some_and(|destination| {
                !matches!(self.destination_is_current(destination), Ok(true))
            }) {
                continue;
            }
            if matches!(
                self.0.runtime.recover_observation(
                    &policy.target,
                    &policy.arguments,
                    recovery.web_attempt,
                ),
                Ok(true)
            ) && !self.0.stopping.load(Ordering::Acquire)
            {
                self.0
                    .store
                    .resume_observation(&recovery, (self.0.clock)())?;
            }
        }
        Ok(())
    }
    fn prepare_source(
        &self,
        plan: Option<&crate::monitoring::Monitoring>,
        target: &Target,
        arguments: &Value,
    ) -> Result<(Route, bool)> {
        let Some(plan) = plan else {
            return self
                .0
                .runtime
                .prepare(target, arguments)
                .map(|route| (route, false));
        };
        let contract = self.0.runtime.prepare_monitoring(target, arguments)?;
        let missing = plan
            .required_fields()
            .into_iter()
            .filter(|field| !contract.fields.iter().any(|available| available == field))
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            return Err(TargetBlocked(format!(
                "Campos requeridos que la fuente no ofrece: {}",
                missing.join(", ")
            ))
            .into());
        }
        if matches!(contract.route, Route::Web | Route::Http)
            && contract.complete_identity.as_deref() != Some(plan.source.identity_field.as_str())
            && plan.conditions.iter().any(|condition| {
                matches!(
                    condition,
                    crate::monitoring::Condition::ImportantMessage { .. }
                        | crate::monitoring::Condition::RelevantItem { .. }
                )
            })
        {
            return Err(TargetBlocked(format!(
                "Para confirmar mensajes nuevos o revisar elementos, la función web debe acreditar cobertura completa del ámbito acordado e identidad estable por {}",
                plan.source.identity_field
            )).into());
        }
        if contract.incremental {
            if arguments.get("cursor").is_some() || arguments.get("include_existing").is_some() {
                return Err(TargetBlocked("El ejecutor administra el cursor y el histórico se acuerda en monitoring.include_existing".into()).into());
            }
            if plan.conditions.iter().any(|condition| {
                !matches!(
                    condition,
                    crate::monitoring::Condition::ImportantMessage { .. }
                )
            }) {
                return Err(TargetBlocked("Esta fuente incremental acredita mensajes nuevos. Las reglas locales requieren lecturas comparables".into()).into());
            }
        }
        Ok((contract.route, contract.incremental))
    }
    fn flush_notice(&self) -> Result<bool> {
        if let Some(notice) = self.0.store.next_template_notice()? {
            if notice.template.as_ref().is_some_and(|t| t.draft.is_some()) {
                if !self.0.runtime.accept_notice_draft(&notice)? {
                    self.0.store.confirm_template(&notice, false)?;
                }
            } else {
                let delivered = self.0.runtime.legacy_template_receipt(&notice)?;
                self.0.store.confirm_template(&notice, delivered)?;
            }
            return Ok(true);
        }
        let Some(notice) = self.0.store.next_execution_notice()? else {
            return Ok(false);
        };
        self.0.runtime.accept_notice(&notice)?;
        self.0.store.accept_execution_notice(&notice)?;
        Ok(true)
    }
    fn step(&self) -> Result<bool> {
        if !self.0.runner_active || self.0.stopping.load(Ordering::Acquire) {
            return Ok(false);
        }
        let now = (self.0.clock)();
        let (run_id, policy) = match self.0.store.reserve_execution(now)? {
            // Al coincidir con una revisión, permite que la fuente renueve o retire la fecha.
            store::Due::Idle => return self.0.store.detect_deadlines(now),
            store::Due::Advanced => return Ok(true),
            store::Due::Run(id, policy) => (id, policy),
        };
        let monitoring = policy.assignment.document.monitoring.as_ref();
        let report = policy.is_monitoring_report();
        let incremental = if report {
            false
        } else {
            match self.prepare_source(monitoring, &policy.target, &policy.arguments) {
                Ok((route, incremental)) if route == policy.route => incremental,
                Err(error) if error.is::<TargetBusy>() => {
                    self.0
                        .store
                        .finish_execution(run_id, "skipped", "target_busy", None, false)?;
                    return Ok(true);
                }
                Err(error) if !error.is::<TargetBlocked>() => {
                    self.0.store.finish_execution(
                        run_id,
                        "skipped",
                        "preflight_unavailable",
                        None,
                        false,
                    )?;
                    return Ok(true);
                }
                _ => {
                    self.0.store.finish_execution(
                        run_id,
                        "rejected",
                        "preflight_failed",
                        None,
                        true,
                    )?;
                    return Ok(true);
                }
            }
        };
        {
            let accepting = self
                .0
                .ingress
                .lock()
                .map_err(|_| "Entrada de ejecuciones inválida")?;
            if !*accepting
                || self.0.stopping.load(Ordering::Acquire)
                || !self.0.store.dispatch_execution(run_id, (self.0.clock)())?
            {
                self.0.store.finish_execution(
                    run_id,
                    "cancelled",
                    "dispatch_not_permitted",
                    None,
                    false,
                )?;
                return Ok(true);
            }
        }
        if report {
            self.0.store.finish_monitoring_report(run_id)?;
            return Ok(true);
        }
        let result = if let Some(plan) = monitoring {
            let cursor = self.0.store.monitoring_cursor(run_id, &policy)?;
            match self.0.runtime.observe(
                &policy.target,
                &policy.arguments,
                plan,
                cursor.as_deref(),
                incremental,
            ) {
                Ok(observations::Read::Observed(batch)) => {
                    self.0
                        .store
                        .finish_observation(run_id, &policy, cursor.as_deref(), batch)?;
                    if let Some(wake) = &self.0.work_wake {
                        let _ = wake.try_send(());
                    }
                    return Ok(true);
                }
                Ok(observations::Read::Execution(value)) => Ok(value),
                Err(error) => Err(error),
            }
        } else {
            self.0.runtime.execute(&policy.target, &policy.arguments)
        };
        let (state, code, output, pause) = match result {
            Ok(value)
                if monitoring.is_some()
                    && value["status"] == "ok"
                    && value["review_required"] != true =>
            {
                ("rejected", "reading_contract_unavailable", None, false)
            }
            Ok(value) if value["status"] == "ok" && value["review_required"] != true => (
                "succeeded",
                "reported_success",
                monitoring.is_none().then_some(value),
                false,
            ),
            Ok(value)
                if matches!(policy.target, Target::Script { .. })
                    && value["status"] == "execution_failed"
                    && value["review_required"] == false =>
            {
                ("rejected", "controlled_read_failed", None, false)
            }
            Ok(value)
                if matches!(policy.target, Target::Web { .. })
                    && value["executed"] == true
                    && value["review_required"] == false
                    && (value["attempt"]["observation_only"] == true
                        || value["guarded_steps_failure"] == true)
                    && value["attempt"]["state"] == "completed"
                    && value["web_attempt_id"].as_i64().is_some_and(|id| {
                        id > 0 && value["attempt"]["id"].as_i64() == Some(id)
                    }) =>
            {
                ("rejected", "controlled_read_failed", None, false)
            }
            Ok(value)
                if value["executed"] == false
                    && value["review_required"] != true
                    && matches!(
                        value["status"].as_str(),
                        Some("browser_unavailable" | "timeout")
                    ) =>
            {
                ("skipped", "preflight_unavailable", None, false)
            }
            Ok(value)
                if value["executed"] == false
                    || matches!(
                        value["status"].as_str(),
                        Some(
                            "revision_conflict"
                                | "permission_required"
                                | "verification_required"
                                | "function_not_found"
                                | "input_required"
                                | "invalid_arguments"
                        )
                    ) =>
            {
                ("rejected", "rejected_before_effect", None, true)
            }
            Ok(value) => {
                let reference = value["web_attempt_id"]
                    .as_i64()
                    .filter(|id| *id > 0)
                    .map(|id| json!({"web_attempt_id":id}))
                    .or_else(|| {
                        value["attempt_id"]
                            .as_i64()
                            .filter(|id| *id > 0)
                            .map(|id| json!({"mcp_attempt_id":id}))
                    });
                ("uncertain", "effect_unconfirmed", reference, true)
            }
            Err(error) if error.is::<TargetBusy>() => ("skipped", "target_busy", None, false),
            Err(error) if error.is::<TargetBlocked>() => {
                ("rejected", "rejected_before_effect", None, true)
            }
            Err(_) => ("uncertain", "effect_unconfirmed", None, true),
        };
        self.0
            .store
            .finish_execution(run_id, state, code, output, pause)?;
        Ok(true)
    }
    fn process_monitoring_work(&self, processor: &dyn work::Processor) -> Result<bool> {
        let Some(job) = self.0.store.claim_monitoring_work()? else {
            return Ok(false);
        };
        if self.0.stopping.load(Ordering::Acquire) {
            self.0.store.release_monitoring_work(job.id)?;
            return Ok(false);
        }
        let valid_destination = job
            .destination()
            .is_none_or(|destination| matches!(self.destination_is_current(destination), Ok(true)));
        let result = valid_destination.then(|| processor.process(&job, &self.0.stopping));
        self.0.store.finish_monitoring_work(&job, result)?;
        let _ = self.0.wake.try_send(());
        Ok(true)
    }
}
#[cfg(test)]
mod tests;
