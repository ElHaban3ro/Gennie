use super::*;
use crate::AssignmentsModule;
use gennie_core::AppModule;
use gennie_db::Database;
use std::sync::atomic::{AtomicI64, AtomicUsize};
struct Fake {
    guide_ready: AtomicBool,
    effects: AtomicUsize,
    uncertain: AtomicBool,
    busy_preparing: AtomicBool,
    unavailable_preparing: AtomicBool,
    busy_dispatching: AtomicBool,
    recoverable_read: AtomicBool,
    destination_lost: AtomicBool,
    alternate_destination: AtomicBool,
    source_fields: Mutex<Vec<String>>,
    complete_identity: Mutex<Option<String>>,
    observation_pages: Mutex<std::collections::VecDeque<(Option<String>, observations::Batch)>>,
    processor: Mutex<Option<Arc<dyn work::Processor>>>,
    response: Mutex<Option<Value>>,
    accepted: Mutex<Vec<notices::Notice>>,
    notice_down: AtomicBool,
    lose_ack: AtomicBool,
    pause: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
}
impl Default for Fake {
    fn default() -> Self {
        Self {
            guide_ready: AtomicBool::new(true),
            effects: AtomicUsize::new(0),
            uncertain: AtomicBool::new(false),
            busy_preparing: AtomicBool::new(false),
            unavailable_preparing: AtomicBool::new(false),
            busy_dispatching: AtomicBool::new(false),
            recoverable_read: AtomicBool::new(false),
            destination_lost: AtomicBool::new(false),
            alternate_destination: AtomicBool::new(false),
            source_fields: Mutex::new(vec!["id".into(), "due_at".into(), "status".into()]),
            complete_identity: Mutex::new(Some("id".into())),
            observation_pages: Mutex::default(),
            processor: Mutex::default(),
            response: Mutex::new(None),
            accepted: Mutex::new(Vec::new()),
            notice_down: AtomicBool::new(false),
            lose_ack: AtomicBool::new(false),
            pause: Mutex::new(None),
        }
    }
}
impl Runtime for Fake {
    fn recover_observation(&self, _: &Target, _: &Value, attempt: Option<i64>) -> Result<bool> {
        assert!(attempt.is_none_or(|id| id == 812));
        Ok(self.recoverable_read.load(Ordering::SeqCst))
    }
    fn guide_available(&self) -> Result<bool> {
        Ok(self.guide_ready.load(Ordering::SeqCst))
    }
    fn notice_origin(&self, conversation: Option<i64>) -> Result<notices::Delivery> {
        let conversation_id = conversation.unwrap_or(3);
        if self.destination_lost.load(Ordering::SeqCst)
            || !(conversation_id == 3
                || (conversation_id == 4 && self.alternate_destination.load(Ordering::SeqCst)))
        {
            return Err("Destino inexistente".into());
        }
        Ok(notices::Delivery {
            conversation_id,
            bot_id: "gennie".into(),
            epoch: 1,
            provider_thread: Some("origin".into()),
        })
    }
    fn accept_notice(&self, notice: &notices::Notice) -> Result<()> {
        if self.notice_down.load(Ordering::SeqCst) {
            return Err("Receptor no disponible".into());
        }
        let mut accepted = self.accepted.lock().unwrap();
        if let Some(previous) = accepted.iter().find(|n| n.event_key == notice.event_key) {
            assert_eq!(previous, notice);
        } else {
            accepted.push(notice.clone());
        }
        if self.lose_ack.swap(false, Ordering::SeqCst) {
            return Err("Respuesta de recepción perdida".into());
        }
        Ok(())
    }
    fn prepare(&self, _: &Target, _: &Value) -> Result<Route> {
        if self.busy_preparing.load(Ordering::SeqCst) {
            return Err(TargetBusy.into());
        }
        if self.unavailable_preparing.load(Ordering::SeqCst) {
            return Err("El proceso de la fuente no respondió".into());
        }
        Ok(Route::Http)
    }
    fn prepare_monitoring(&self, target: &Target, args: &Value) -> Result<SourceContract> {
        Ok(SourceContract {
            route: self.prepare(target, args)?,
            fields: self.source_fields.lock().unwrap().clone(),
            incremental: false,
            complete_identity: self.complete_identity.lock().unwrap().clone(),
        })
    }
    fn observe(
        &self,
        target: &Target,
        args: &Value,
        _: &crate::monitoring::Monitoring,
        cursor: Option<&str>,
        _: bool,
    ) -> Result<observations::Read> {
        let attempt = self.execute(target, args)?;
        if attempt["status"] != "ok" {
            return Ok(observations::Read::Execution(attempt));
        }
        if let Some((expected, batch)) = self.observation_pages.lock().unwrap().pop_front() {
            assert_eq!(cursor, expected.as_deref());
            return Ok(observations::Read::Observed(batch));
        }
        Ok(observations::Read::Observed(observations::Batch {
            identity: observations::Identity::Stable,
            coverage: observations::Coverage::Complete,
            version: None,
            rows: vec![],
        }))
    }
    fn monitoring_processor(&self) -> Option<Arc<dyn work::Processor>> {
        self.processor.lock().unwrap().clone()
    }
    fn execute(&self, _: &Target, _: &Value) -> Result<Value> {
        if self.busy_dispatching.load(Ordering::SeqCst) {
            return Err(TargetBusy.into());
        }
        self.effects.fetch_add(1, Ordering::SeqCst);
        if let Some((entered, resume)) = self.pause.lock().unwrap().take() {
            entered.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(3)).unwrap();
        }
        if let Some(value) = self.response.lock().unwrap().clone() {
            return Ok(value);
        }
        if self.uncertain.load(Ordering::SeqCst) {
            Err("private transport details".into())
        } else {
            Ok(json!({"status":"ok","value":"fixture-result"}))
        }
    }
}
fn setup() -> (Controller, Arc<AtomicI64>, Arc<Fake>, Reference) {
    let db = Database::memory().unwrap();
    db.migrate("events", AssignmentsModule.migrations())
        .unwrap();
    setup_with(db)
}
fn setup_with(db: Database) -> (Controller, Arc<AtomicI64>, Arc<Fake>, Reference) {
    let store = Store::new(db);
    let document=serde_json::from_value(json!({"title":"Resumen","description":"Consultar novedades","kind":"recurring","priority":"normal","status":"active","timezone":"America/Bogota","recurrence":{"frequency":"daily","local_time":"08:00"},"preparation":{"interval_minutes":1,"rationale":"Revisión de prueba"},"method":{"plugin_id":"fixture","functions":["read"]},"authorization":{"scope":"Consultar solo este dato","allowed_routes":["http"]}})).unwrap();
    let row = store.create("fixture", document).unwrap();
    let reference = Reference {
        id: row.id,
        instance_id: row.instance_id,
        revision: row.revision,
    };
    let clock = Arc::new(AtomicI64::new(
        schedule::epoch("2026-10-29T12:00:00Z").unwrap(),
    ));
    let c = clock.clone();
    let runtime = Arc::new(Fake::default());
    let (wake, _) = mpsc::sync_channel(1);
    let controller = Controller(Arc::new(Inner {
        store,
        runtime: runtime.clone(),
        clock: Arc::new(move || c.load(Ordering::SeqCst)),
        ingress: Mutex::new(true),
        stopping: AtomicBool::new(false),
        storage_failed: AtomicBool::new(false),
        runner_active: true,
        wake,
        work_wake: None,
    }));
    (controller, clock, runtime, reference)
}
fn configuration(reference: Reference) -> Configure {
    Configure {
        contextual_notice: false,
        delivery: None,
        assignment: reference,
        expected_policy_revision: 0,
        trigger: Trigger::Preparation,
        dst: DstPolicy {
            repeated: crate::schedule::RepeatedTime::Earlier,
            missing: crate::schedule::MissingTime::Skip,
        },
        target: Target::Web {
            plugin_id: "fixture".into(),
            function: "read".into(),
            revision: 1,
        },
        arguments: json!({}),
        misfire: Misfire::RunLatest,
        max_lateness_minutes: 1,
        until: None,
        enabled: true,
    }
}
fn policies(c: &Controller, id: i64) -> Value {
    c.request(json!({"action":"list","assignment_id":id}))
        .unwrap()
}
fn runs(c: &Controller, id: &str) -> Value {
    c.request(json!({"action":"runs","policy_id":id})).unwrap()
}
#[test]
fn empty_authorized_routes_do_not_allow_execution_configuration() {
    let (controller, _, runtime, reference) = setup();
    let record = controller.0.store.get(reference.id).unwrap();
    let mut document = record.document;
    document
        .authorization
        .as_mut()
        .unwrap()
        .allowed_routes
        .clear();
    let saved = controller
        .0
        .store
        .update(reference.id, reference.revision, document)
        .unwrap();
    let reference = Reference {
        id: saved.id,
        instance_id: saved.instance_id,
        revision: saved.revision,
    };
    let error = controller.configure(configuration(reference)).unwrap_err();
    assert!(error.to_string().contains("vía no está autorizada"));
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn upcoming_times_choose_the_earliest_current_policy_without_dispatch_or_writes() {
    let (c, _, runtime, reference) = setup();
    let id = reference.id;
    let preparation = c.configure(configuration(reference.clone())).unwrap();
    let mut delivery = configuration(reference);
    delivery.trigger = Trigger::Delivery;
    let delivery = c.configure(delivery).unwrap();
    let revision = c.0.store.revision();
    let next = c.0.store.upcoming_execution_times(&[id]).unwrap();
    assert_eq!(
        next.get(&id),
        preparation["next_at"].as_str().map(String::from).as_ref()
    );
    assert_eq!(c.0.store.revision(), revision);
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
    assert!(
        c.0.store
            .upcoming_execution_times(&[id + 1])
            .unwrap()
            .is_empty()
    );
    c.request(json!({"action":"pause","policy_id":preparation["id"],"expected_revision":1}))
        .unwrap();
    let next = c.0.store.upcoming_execution_times(&[id]).unwrap();
    assert_eq!(
        next.get(&id),
        delivery["next_at"].as_str().map(String::from).as_ref()
    );
    c.request(json!({"action":"pause","policy_id":delivery["id"],"expected_revision":1}))
        .unwrap();
    assert!(
        c.0.store
            .upcoming_execution_times(&[id])
            .unwrap()
            .is_empty()
    );
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn upcoming_times_omit_stale_documents_and_reused_assignment_instances() {
    let (c, _, runtime, reference) = setup();
    let id = reference.id;
    c.configure(configuration(reference)).unwrap();
    let mut row = c.0.store.get(id).unwrap();
    row.document.description = "Objetivo cambiado".into();
    let updated = c.0.store.update(id, row.revision, row.document).unwrap();
    assert!(
        c.0.store
            .upcoming_execution_times(&[id])
            .unwrap()
            .is_empty()
    );
    let mut cfg = configuration(Reference {
        id,
        instance_id: updated.instance_id.clone(),
        revision: updated.revision,
    });
    cfg.expected_policy_revision = 1;
    c.configure(cfg).unwrap();
    assert!(
        c.0.store
            .upcoming_execution_times(&[id])
            .unwrap()
            .contains_key(&id)
    );
    c.0.store.delete(id, updated.revision).unwrap();
    let replacement = c.0.store.create("replacement", updated.document).unwrap();
    assert_eq!(replacement.id, id);
    assert_ne!(replacement.instance_id, updated.instance_id);
    assert!(
        c.0.store
            .upcoming_execution_times(&[id])
            .unwrap()
            .is_empty()
    );
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn upcoming_times_are_bounded_and_reject_invalid_persisted_dates_without_dispatch() {
    let (c, _, runtime, reference) = setup();
    let id = reference.id;
    let policy = c.configure(configuration(reference)).unwrap();
    assert!(c.0.store.upcoming_execution_times(&[]).unwrap().is_empty());
    assert!(c.0.store.upcoming_execution_times(&[0]).is_err());
    assert!(c.0.store.upcoming_execution_times(&[id; 101]).is_err());
    c.0.store
        .db
        .with_connection(|connection| {
            connection.execute(
                "UPDATE assignment_execution_policies SET next_at='invalid' WHERE id=?1",
                [policy["id"].as_str().unwrap()],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(c.0.store.upcoming_execution_times(&[id]).is_err());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn contextual_notices_require_explicit_scope_origin_and_available_guide_without_consulting_it() {
    let (c, clock, runtime, reference) = setup();
    let id = reference.id;
    let mut cfg = configuration(reference);
    cfg.contextual_notice = true;
    assert!(c.configure(cfg.clone()).is_err());
    cfg.delivery = Some(runtime.notice_origin(None).unwrap());
    assert!(c.configure(cfg.clone()).is_err());
    let mut row = c.0.store.get(id).unwrap();
    row.document.follow_up = Some(crate::FollowUpPolicy {
        scope: "Cambios de la fuente acordada".into(),
        signals: vec!["¿Hay un bloqueo nuevo?".into()],
        decision_guidance: "Evita repetir preguntas mientras espero".into(),
        recontact_interval_minutes: None,
        action_scope: None,
    });
    let updated = c.0.store.update(id, row.revision, row.document).unwrap();
    cfg.assignment.revision = updated.revision;
    runtime.guide_ready.store(false, Ordering::SeqCst);
    assert!(c.configure(cfg.clone()).is_err());
    runtime.guide_ready.store(true, Ordering::SeqCst);
    let mut wrong = cfg.clone();
    wrong.trigger = Trigger::Delivery;
    assert!(c.configure(wrong).is_err());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
    let policy = c.configure(cfg).unwrap();
    assert_eq!(policy["configuration"]["contextual_notice"], true);
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let notice = c.0.store.next_execution_notice().unwrap().unwrap();
    let criteria = notice.guidance.unwrap();
    assert_eq!(criteria.scope, "Cambios de la fuente acordada");
    assert_eq!(criteria.signals.len(), 1);
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    let run = notice.run_id;
    let origin = runtime.notice_origin(None).unwrap();
    assert!(c.0.store.contextual_notice_permitted(run, &origin).unwrap());
    let mut other = origin.clone();
    other.epoch += 1;
    assert!(!c.0.store.contextual_notice_permitted(run, &other).unwrap());
    let paused = c
        .request(json!({"action":"pause","policy_id":policy["id"],"expected_revision":1}))
        .unwrap();
    assert!(c.0.store.contextual_notice_permitted(run, &origin).unwrap());
    runtime.guide_ready.store(false, Ordering::SeqCst);
    let revoked=c.request(json!({"action":"revoke_guide","policy_id":policy["id"],"expected_revision":paused["revision"]})).unwrap();
    assert_eq!(revoked["configuration"]["contextual_notice"], false);
    assert!(revoked["configuration"]["delivery"].is_null());
    assert_eq!(revoked["enabled"], false);
    assert!(!c.0.store.contextual_notice_permitted(run, &origin).unwrap());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    assert_eq!(
        c.0.store.execution_run_details(run).unwrap()["configuration"]["contextual_notice"],
        true
    );
}
#[test]
fn occurrence_is_reserved_once_and_rollback_of_clock_never_repeats_it() {
    let (c, clock, runtime, reference) = setup();
    let id = reference.id;
    let policy = c.configure(configuration(reference)).unwrap();
    let pid = policy["id"].as_str().unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert!(!c.step().unwrap());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    clock.fetch_sub(30, Ordering::SeqCst);
    assert!(!c.step().unwrap());
    clock.fetch_add(90, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 2);
    assert_eq!(runs(&c, pid)["runs"].as_array().unwrap().len(), 2);
    assert_eq!(policies(&c, id)["policies"][0]["enabled"], true);
}
#[test]
fn overlapping_web_read_skips_one_occurrence_and_the_next_still_runs() {
    for during_prepare in [true, false] {
        let (c, clock, runtime, reference) = setup();
        let busy = if during_prepare {
            &runtime.busy_preparing
        } else {
            &runtime.busy_dispatching
        };
        let id = reference.id;
        let policy = c.configure(configuration(reference)).unwrap();
        let pid = policy["id"].as_str().unwrap();

        clock.fetch_add(60, Ordering::SeqCst);
        assert!(c.step().unwrap());

        busy.store(true, Ordering::SeqCst);
        clock.fetch_add(60, Ordering::SeqCst);
        assert!(c.step().unwrap());
        let next = &policies(&c, id)["policies"][0];
        assert_eq!(next["state"], "active");
        assert_eq!(
            next["next_at"],
            schedule::utc(clock.load(Ordering::SeqCst) + 60).unwrap()
        );
        let skipped = &runs(&c, pid)["runs"][0];
        assert_eq!(skipped["state"], "skipped");
        assert_eq!(skipped["code"], "target_busy");
        assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);

        busy.store(false, Ordering::SeqCst);
        clock.fetch_add(60, Ordering::SeqCst);
        assert!(c.step().unwrap());
        assert!(!c.step().unwrap());
        assert_eq!(runs(&c, pid)["runs"][0]["state"], "succeeded");
        assert_eq!(runtime.effects.load(Ordering::SeqCst), 2);
    }
}

#[test]
fn restart_recovers_the_read_calendar_without_replaying_or_unpausing_manual_work() {
    for (interrupted_on_restart, recoverable, manually_paused) in [
        (false, true, false),
        (true, true, false),
        (false, false, false),
        (false, true, true),
    ] {
        let (c, clock, runtime, reference) = setup();
        let assignment_id = reference.id;
        let configured = c.configure(configuration(reference)).unwrap();
        let policy_id = configured["id"].as_str().unwrap();
        clock.fetch_add(60, Ordering::SeqCst);
        if interrupted_on_restart {
            let now = clock.load(Ordering::SeqCst);
            let store::Due::Run(run, _) = c.0.store.reserve_execution(now).unwrap() else {
                panic!("el calendario debe reservar la revisión");
            };
            assert!(c.0.store.dispatch_execution(run, now).unwrap());
            c.0.store.recover_executions().unwrap();
        } else {
            *runtime.response.lock().unwrap() = Some(json!({
                "status":"result_uncertain","review_required":true,"web_attempt_id":812
            }));
            assert!(c.step().unwrap());
        }
        assert_eq!(
            policies(&c, assignment_id)["policies"][0]["state"],
            "review_required"
        );
        if manually_paused {
            c.0.store.pause_execution(policy_id, 1).unwrap();
        }
        let previous_calls = runtime.effects.load(Ordering::SeqCst);
        runtime
            .recoverable_read
            .store(recoverable, Ordering::SeqCst);
        *runtime.response.lock().unwrap() = None;
        c.recover_observations().unwrap();
        c.0.store.recover_executions().unwrap();
        c.recover_observations().unwrap();
        assert!(!c.step().unwrap());
        assert_eq!(runtime.effects.load(Ordering::SeqCst), previous_calls);
        let should_resume = recoverable && !manually_paused;
        let current = &policies(&c, assignment_id)["policies"][0];
        assert_eq!(current["enabled"], should_resume);
        assert_eq!(
            current["state"],
            if should_resume {
                "active"
            } else {
                "review_required"
            }
        );
        if should_resume {
            let past = &runs(&c, policy_id)["runs"][0];
            assert_eq!(past["state"], "cancelled");
            assert_eq!(past["code"], "interrupted_read");
            assert_eq!(current["revision"], 1);
            clock.fetch_add(60, Ordering::SeqCst);
            assert!(c.step().unwrap());
            assert_eq!(runs(&c, policy_id)["runs"][0]["state"], "succeeded");
            assert_eq!(runtime.effects.load(Ordering::SeqCst), previous_calls + 1);
        }
    }
}

#[test]
fn a_shared_review_preserves_the_other_calendars_next_occurrence() {
    let (c, clock, runtime, reference) = setup();
    let mut second = c.0.store.get(reference.id).unwrap().document;
    second.title = "Segundo resumen".into();
    let second = c.0.store.create("second_fixture", second).unwrap();
    let first_policy = c.configure(configuration(reference)).unwrap();
    let second_policy = c.configure(configuration(reference_of(&second))).unwrap();

    clock.fetch_add(60, Ordering::SeqCst);
    *runtime.response.lock().unwrap() = Some(json!({
        "status":"result_uncertain","review_required":true,"web_attempt_id":812
    }));
    assert!(c.step().unwrap());
    assert!(c.step().unwrap());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    let policy_ids = [
        first_policy["id"].as_str().unwrap(),
        second_policy["id"].as_str().unwrap(),
    ];
    assert!(
        policy_ids
            .iter()
            .any(|id| runs(&c, id)["runs"][0]["code"] == "target_review_pending")
    );

    runtime.recoverable_read.store(true, Ordering::SeqCst);
    *runtime.response.lock().unwrap() = None;
    c.recover_observations().unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert!(c.step().unwrap());
    for id in policy_ids {
        assert_eq!(runs(&c, id)["runs"][0]["state"], "succeeded");
    }
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 3);
}

#[test]
fn starting_the_runner_rearms_an_interrupted_read_by_itself() {
    let (c, clock, runtime, reference) = setup();
    let assignment_id = reference.id;
    let configured = c.configure(configuration(reference)).unwrap();
    let policy_id = configured["id"].as_str().unwrap();
    let now = clock.fetch_add(60, Ordering::SeqCst) + 60;
    let store::Due::Run(run, _) = c.0.store.reserve_execution(now).unwrap() else {
        panic!("el calendario debe reservar la revisión");
    };
    assert!(c.0.store.dispatch_execution(run, now).unwrap());
    runtime.recoverable_read.store(true, Ordering::SeqCst);

    let path = std::env::temp_dir().join(format!("gennie-recovery-{}.lock", std::process::id()));
    let runner_clock = clock.clone();
    let mut runner = Runner::start_with_clock(
        c.0.store.clone(),
        runtime.clone(),
        ExecutionLock::acquire(&path).unwrap(),
        Arc::new(move || runner_clock.load(Ordering::SeqCst)),
    )
    .unwrap();
    let wait_for = |expected| {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while runs(&c, policy_id)["runs"][0]["state"] != expected {
            assert!(
                std::time::Instant::now() < deadline,
                "se esperaba {expected}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    wait_for("cancelled");
    assert_eq!(
        policies(&c, assignment_id)["policies"][0]["state"],
        "active"
    );
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);

    clock.fetch_add(60, Ordering::SeqCst);
    let _ = runner.controller.0.wake.try_send(());
    wait_for("succeeded");
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    runner.join().unwrap();
    drop(runner);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn graceful_shutdown_waits_for_the_dispatched_receipt_with_a_bounded_grace() {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    for finishes_during_grace in [true, false] {
        let (c, clock, runtime, reference) = setup();
        let lock = std::env::temp_dir().join(format!(
            "gennie-execution-shutdown-{}-{}.lock",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let now = clock.clone();
        let mut runner = Runner::start_with_clock(
            c.0.store.clone(),
            runtime.clone(),
            ExecutionLock::acquire(&lock).unwrap(),
            Arc::new(move || now.load(Ordering::SeqCst)),
        )
        .unwrap();
        let controller = runner.controller();
        let policy = controller.configure(configuration(reference)).unwrap();
        let policy_id = policy["id"].as_str().unwrap();
        let (entered, observed) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        *runtime.pause.lock().unwrap() = Some((entered, wait));
        clock.fetch_add(60, Ordering::SeqCst);
        let _ = controller.0.wake.try_send(());
        observed.recv_timeout(Duration::from_secs(2)).unwrap();

        let finished = if finishes_during_grace {
            let worker = controller.clone();
            let responder = std::thread::spawn(move || {
                while !worker.0.stopping.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                std::thread::sleep(Duration::from_millis(40));
                release.send(()).unwrap();
            });
            let finished = runner.wait_for_running_execution(Duration::from_secs(2));
            responder.join().unwrap();
            finished
        } else {
            let finished = runner.wait_for_running_execution(Duration::from_millis(20));
            runtime.uncertain.store(true, Ordering::SeqCst);
            release.send(()).unwrap();
            finished
        };
        runner.join().unwrap();
        assert_eq!(finished, finishes_during_grace);
        assert_eq!(
            runs(&c, policy_id)["runs"][0]["state"],
            if finishes_during_grace {
                "succeeded"
            } else {
                "uncertain"
            }
        );
        assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
        drop(runner);
        std::fs::remove_file(lock).unwrap();
    }
}

#[test]
fn temporary_source_failure_keeps_the_next_occurrence() {
    for during_preparation in [true, false] {
        let (controller, clock, runtime, reference) = setup();
        let id = reference.id;
        let policy = controller.configure(configuration(reference)).unwrap();
        let policy_id = policy["id"].as_str().unwrap();
        if during_preparation {
            runtime.unavailable_preparing.store(true, Ordering::SeqCst);
        } else {
            *runtime.response.lock().unwrap() = Some(json!({
                "status":"timeout","executed":false,"review_required":false
            }));
        }

        clock.fetch_add(60, Ordering::SeqCst);
        assert!(controller.step().unwrap());
        let attempt = &runs(&controller, policy_id)["runs"][0];
        assert_eq!(attempt["state"], "skipped");
        assert_eq!(attempt["code"], "preflight_unavailable");
        let current = &policies(&controller, id)["policies"][0];
        assert_eq!(current["state"], "active");
        assert_eq!(
            current["next_at"],
            schedule::utc(clock.load(Ordering::SeqCst) + 60).unwrap()
        );
        assert!(!controller.step().unwrap());
        assert_eq!(
            runtime.effects.load(Ordering::SeqCst),
            usize::from(!during_preparation)
        );

        runtime.unavailable_preparing.store(false, Ordering::SeqCst);
        *runtime.response.lock().unwrap() = None;
        clock.fetch_add(60, Ordering::SeqCst);
        assert!(controller.step().unwrap());
        assert_eq!(
            runs(&controller, policy_id)["runs"][0]["state"],
            "succeeded"
        );
    }
}

#[test]
fn missed_policy_coalesces_or_skips_without_a_backlog() {
    for latest in [false, true] {
        let (c, clock, runtime, reference) = setup();
        let mut cfg = configuration(reference);
        if !latest {
            cfg.misfire = Misfire::SkipMissed;
        }
        let policy = c.configure(cfg).unwrap();
        let pid = policy["id"].as_str().unwrap();
        clock.fetch_add(190, Ordering::SeqCst);
        assert!(c.step().unwrap());
        assert!(!c.step().unwrap());
        assert_eq!(runtime.effects.load(Ordering::SeqCst), usize::from(latest));
        assert_eq!(
            runs(&c, pid)["runs"][0]["state"],
            if latest { "succeeded" } else { "skipped" }
        );
    }
}
#[test]
fn changed_document_identity_or_authorization_prevents_dispatch() {
    let (c, clock, runtime, reference) = setup();
    let id = reference.id;
    c.configure(configuration(reference)).unwrap();
    let mut row = c.0.store.get(id).unwrap();
    row.document.authorization = None;
    row.document.method = None;
    c.0.store.update(id, row.revision, row.document).unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
    assert_eq!(policies(&c, id)["policies"][0]["state"], "stale");
}
#[test]
fn controlled_read_failure_is_recorded_without_requiring_effect_review() {
    for observation_only in [true, false] {
        let (controller, clock, runtime, reference) = setup();
        let policy = controller
            .configure(configuration(reference.clone()))
            .unwrap();
        let mut response = json!({"status":"timeout","review_required":false,"executed":true,"web_attempt_id":7,"attempt":{"observation_only":observation_only,"state":"completed","id":7}});
        if !observation_only {
            response["guarded_steps_failure"] = json!(true);
        }
        *runtime.response.lock().unwrap() = Some(response);
        clock.fetch_add(60, Ordering::SeqCst);
        assert!(controller.step().unwrap());
        let page = runs(&controller, policy["id"].as_str().unwrap());
        assert_eq!(page["runs"][0]["state"], "rejected");
        assert_eq!(page["runs"][0]["code"], "controlled_read_failed");
        assert_eq!(
            policies(&controller, reference.id)["policies"][0]["state"],
            "active"
        );
        assert!(!controller.step().unwrap());
    }
}

#[test]
fn result_uncertainty_blocks_other_arguments_and_requires_human_review() {
    let (c, clock, runtime, reference) = setup();
    let mut cfg = configuration(reference.clone());
    let policy = c.configure(cfg.clone()).unwrap();
    let pid = policy["id"].as_str().unwrap();
    runtime.uncertain.store(true, Ordering::SeqCst);
    clock.fetch_add(60, Ordering::SeqCst);
    c.step().unwrap();
    clock.fetch_add(600, Ordering::SeqCst);
    assert!(!c.step().unwrap());
    let page = runs(&c, pid);
    assert_eq!(page["runs"][0]["state"], "uncertain");
    assert!(!page.to_string().contains("private transport"));
    cfg.expected_policy_revision = 1;
    cfg.arguments = json!({"other":"arguments"});
    assert!(c.configure(cfg.clone()).is_err());
    c.request(json!({"action":"reconcile","run_id":page["runs"][0]["id"],"resolution":"applied"}))
        .unwrap();
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    assert_eq!(policies(&c, reference.id)["policies"][0]["enabled"], false);
    runtime.uncertain.store(false, Ordering::SeqCst);
    c.configure(cfg).unwrap();
    assert!(!c.step().unwrap());
}
#[test]
fn web_and_mcp_review_receipts_pause_without_retaining_private_results() {
    for (key, response) in [
        (
            "web_attempt_id",
            json!({"status":"ok","review_required":true,"executed":true,"web_attempt_id":7,"attempt":{"private":"PRIVATE_RESULT"},"data":"PRIVATE_RESULT"}),
        ),
        (
            "mcp_attempt_id",
            json!({"status":"tool_failed","review_required":true,"executed":true,"attempt_id":7,"data":"PRIVATE_RESULT"}),
        ),
    ] {
        let (controller, clock, runtime, reference) = setup();
        let policy = controller
            .configure(configuration(reference.clone()))
            .unwrap();
        *runtime.response.lock().unwrap() = Some(response);
        clock.fetch_add(60, Ordering::SeqCst);
        assert!(controller.step().unwrap());
        let page = runs(&controller, policy["id"].as_str().unwrap());
        let run = page["runs"][0]["id"].as_i64().unwrap();
        let details = controller.0.store.execution_run_details(run).unwrap();
        assert_eq!(details["state"], "uncertain");
        assert_eq!(details["output"], json!({key:7}));
        assert!(!details.to_string().contains("PRIVATE_RESULT"));
        assert_eq!(
            policies(&controller, reference.id)["policies"][0]["enabled"],
            false
        );
        clock.fetch_add(600, Ordering::SeqCst);
        assert!(!controller.step().unwrap());
        assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    }
}
#[test]
fn completion_write_failure_does_not_allow_another_effect() {
    let (c, clock, runtime, reference) = setup();
    let policy = c.configure(configuration(reference)).unwrap();
    let pid = policy["id"].as_str().unwrap();
    c.0.store.db.with_connection(|db|{db.execute_batch("CREATE TRIGGER refuse_completed BEFORE UPDATE ON assignment_execution_runs WHEN NEW.state='succeeded' BEGIN SELECT RAISE(ABORT,'fixture'); END;")?;Ok(())}).unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().is_err());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    c.0.store.recover_executions().unwrap();
    clock.fetch_add(120, Ordering::SeqCst);
    assert!(!c.step().unwrap());
    assert_eq!(runs(&c, pid)["runs"][0]["state"], "uncertain");
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
}
#[test]
fn pausing_during_io_does_not_block_or_reenable_the_policy_after_completion() {
    let (c, clock, runtime, reference) = setup();
    let policy = c.configure(configuration(reference.clone())).unwrap();
    let pid = policy["id"].as_str().unwrap();
    let (entered, wait) = mpsc::channel();
    let (resume, proceed) = mpsc::channel();
    *runtime.pause.lock().unwrap() = Some((entered, proceed));
    clock.fetch_add(60, Ordering::SeqCst);
    let worker = c.clone();
    let thread = std::thread::spawn(move || worker.step());
    wait.recv_timeout(Duration::from_secs(2)).unwrap();
    c.request(json!({"action":"pause","policy_id":pid,"expected_revision":1}))
        .unwrap();
    resume.send(()).unwrap();
    thread.join().unwrap().unwrap();
    assert_eq!(policies(&c, reference.id)["policies"][0]["enabled"], false);
    clock.fetch_add(600, Ordering::SeqCst);
    assert!(!c.step().unwrap());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
}
#[test]
fn reservation_failure_sends_nothing_and_expiration_is_enforced() {
    let (c, clock, runtime, reference) = setup();
    let mut cfg = configuration(reference);
    cfg.until = Some(schedule::utc(clock.load(Ordering::SeqCst) + 90).unwrap());
    let policy = c.configure(cfg).unwrap();
    let pid = policy["id"].as_str().unwrap();
    c.0.store.db.with_connection(|db|{db.execute_batch("CREATE TRIGGER refuse_reservation BEFORE INSERT ON assignment_execution_runs BEGIN SELECT RAISE(ABORT,'fixture'); END;")?;Ok(())}).unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().is_err());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
    c.0.store
        .db
        .with_connection(|db| {
            db.execute_batch("DROP TRIGGER refuse_reservation")?;
            Ok(())
        })
        .unwrap();
    clock.fetch_add(40, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert_eq!(runs(&c, pid)["runs"][0]["state"], "skipped");
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
}
#[test]
fn runner_has_an_exclusive_lifecycle_and_rejects_late_requests() {
    let (c, _, runtime, _) = setup();
    let path = std::env::temp_dir().join(format!(
        "gennie-scheduler-{}-{}.lock",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut runner = Runner::start(c.0.store.clone(), runtime.clone(), &path).unwrap();
    assert!(Runner::start(c.0.store.clone(), runtime.clone(), &path).is_err());
    let controller = runner.controller();
    runner.close_ingress().unwrap();
    assert!(
        controller
            .request(json!({"action":"list","assignment_id":1}))
            .is_err()
    );
    runner.join().unwrap();
    drop(runner);
    std::fs::remove_file(path).unwrap();
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn reopening_a_dispatched_run_requires_review_and_preserves_its_original_version() {
    let (c, clock, runtime, reference) = setup();
    let mut cfg = configuration(reference.clone());
    cfg.arguments = json!({"query":"original"});
    cfg.delivery = Some(runtime.notice_origin(None).unwrap());
    let policy = c.configure(cfg).unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    let store::Due::Run(run_id, _) =
        c.0.store
            .reserve_execution(clock.load(Ordering::SeqCst))
            .unwrap()
    else {
        panic!("expected reservation")
    };
    assert!(
        c.0.store
            .dispatch_execution(run_id, clock.load(Ordering::SeqCst))
            .unwrap()
    );
    let path = std::env::temp_dir().join(format!(
        "gennie-execution-recovery-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    c.0.store
        .db
        .with_connection(|db| {
            db.execute("VACUUM INTO ?1", [path.to_str().unwrap()])?;
            Ok(())
        })
        .unwrap();
    let db = Database::open(&path, 50).unwrap();
    db.migrate("events", AssignmentsModule.migrations())
        .unwrap();
    let reopened = Store::new(db.clone());
    let before = reopened.revision();
    reopened.recover_executions().unwrap();
    assert_ne!(before, reopened.revision());
    let detail = reopened.execution_run_details(run_id).unwrap();
    assert_eq!(detail["state"], "uncertain");
    assert_eq!(
        detail["configuration"]["arguments"],
        json!({"query":"original"})
    );
    assert!(matches!(
        reopened
            .reserve_execution(clock.load(Ordering::SeqCst) + 600)
            .unwrap(),
        store::Due::Idle
    ));
    assert_eq!(
        reopened.execution_policies(reference.id).unwrap()["policies"][0]["state"],
        "review_required"
    );
    assert!(
        reopened
            .execution_runs(policy["id"].as_str().unwrap(), None)
            .unwrap()["runs"][0]
            .get("output")
            .is_none()
    );
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
    let pending = reopened.next_execution_notice().unwrap().unwrap();
    assert_eq!(pending.state, "uncertain");
    db.close().unwrap();
    let file_db = Database::open(&path, 50).unwrap();
    file_db
        .migrate("events", AssignmentsModule.migrations())
        .unwrap();
    assert_eq!(
        Store::new(file_db.clone())
            .next_execution_notice()
            .unwrap()
            .unwrap(),
        pending
    );
    file_db.close().unwrap();
    for file in [
        path.clone(),
        path.with_extension("sqlite-wal"),
        path.with_extension("sqlite-shm"),
    ] {
        let _ = std::fs::remove_file(file);
    }
}

#[test]
fn bot_reads_only_consented_results_in_its_exact_origin_without_an_effect() {
    for consent in [false, true] {
        let (c, clock, runtime, reference) = setup();
        let id = reference.id;
        let mut cfg = configuration(reference);
        cfg.arguments = json!({"private_argument":"DO_NOT_EXPOSE_ARGUMENTS"});
        if consent {
            cfg.delivery = Some(runtime.notice_origin(None).unwrap());
        }
        let policy = c.configure(cfg).unwrap();
        clock.fetch_add(60, Ordering::SeqCst);
        c.step().unwrap();
        let run = runs(&c, policy["id"].as_str().unwrap())["runs"][0]["id"]
            .as_i64()
            .unwrap();
        let origin = crate::proposals::Origin {
            conversation_id: 3,
            epoch: 1,
        };
        let result = c.0.store.execution_for_origin(run, &origin);
        if consent {
            let result = result.unwrap();
            assert_eq!(result["read_only"], true);
            assert_eq!(result["execution"]["state"], "succeeded");
            assert!(
                result["execution"]["output"]
                    .to_string()
                    .contains("fixture-result")
            );
            assert!(!result.to_string().contains("DO_NOT_EXPOSE_ARGUMENTS"));
        } else {
            assert!(result.is_err());
        }
        for wrong in [
            crate::proposals::Origin {
                conversation_id: 4,
                epoch: 1,
            },
            crate::proposals::Origin {
                conversation_id: 3,
                epoch: 2,
            },
        ] {
            assert!(c.0.store.execution_for_origin(run, &wrong).is_err());
        }
        let mut registry = gennie_mcp::Registry::default();
        let stored = origin.clone();
        registry
            .register(crate::tools::tools_with_origin(
                c.0.store.clone(),
                Arc::new(move || Ok(Some(stored.clone()))),
            ))
            .unwrap();
        let response=registry.respond(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"assignments_execution_get","arguments":{"run_id":run}}})).unwrap();
        assert_eq!(response["result"]["isError"], !consent);
        assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
        assert!(!c.step().unwrap());
        assert_eq!(policies(&c, id)["policies"][0]["enabled"], true);
    }
}

#[test]
fn scoped_activity_discovers_quiet_results_with_paging_without_bodies_or_reused_id_leaks() {
    let (c, clock, runtime, reference) = setup();
    let id = reference.id;
    let mut cfg = configuration(reference);
    cfg.delivery = Some(runtime.notice_origin(None).unwrap());
    c.configure(cfg).unwrap();
    for _ in 0..3 {
        clock.fetch_add(60, Ordering::SeqCst);
        c.step().unwrap();
    }
    let origin = crate::proposals::Origin {
        conversation_id: 3,
        epoch: 1,
    };
    let mut before = None;
    for expected in (1..=3).rev() {
        let page =
            c.0.store
                .execution_activity_for_origin(id, &origin, before, 1)
                .unwrap();
        assert_eq!(page["executions"].as_array().unwrap().len(), 1);
        assert_eq!(page["executions"][0]["run_id"], expected);
        assert_eq!(page["executions"][0]["has_output"], true);
        assert!(!page.to_string().contains("fixture-result"));
        assert!(page["executions"][0].get("arguments").is_none());
        before = page["next_before"].as_i64();
        assert_eq!(before.is_some(), expected > 1);
    }
    for wrong in [
        crate::proposals::Origin {
            conversation_id: 4,
            epoch: 1,
        },
        crate::proposals::Origin {
            conversation_id: 3,
            epoch: 2,
        },
    ] {
        assert!(
            c.0.store
                .execution_activity_for_origin(id, &wrong, None, 20)
                .unwrap()["executions"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
    assert!(
        c.0.store
            .execution_activity_for_origin(id, &origin, Some(0), 20)
            .is_err()
    );
    assert!(
        c.0.store
            .execution_activity_for_origin(id, &origin, None, 51)
            .is_err()
    );
    let mut registry = gennie_mcp::Registry::default();
    let saved = origin.clone();
    registry
        .register(crate::tools::tools_with_origin(
            c.0.store.clone(),
            Arc::new(move || Ok(Some(saved.clone()))),
        ))
        .unwrap();
    let result=registry.respond(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"assignments_execution_list","arguments":{"assignment_id":id,"limit":2}}})).unwrap();
    assert_eq!(result["result"]["isError"], false);
    let body: Value =
        serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["executions"].as_array().unwrap().len(), 2);
    let old = c.0.store.get(id).unwrap();
    c.0.store.delete(id, old.revision).unwrap();
    let fresh =
        c.0.store
            .create("replacement-activity", old.document)
            .unwrap();
    assert_eq!(fresh.id, id);
    assert_ne!(fresh.instance_id, old.instance_id);
    assert!(
        c.0.store
            .execution_activity_for_origin(fresh.id, &origin, None, 20)
            .unwrap()["executions"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 3);
}
#[test]
fn notices_are_opt_in_and_lost_receipts_do_not_repeat_execution() {
    let (c, clock, runtime, reference) = setup();
    let mut cfg = configuration(reference);
    let mut wrong = runtime.notice_origin(None).unwrap();
    wrong.epoch = 2;
    cfg.delivery = Some(wrong);
    assert!(c.configure(cfg.clone()).is_err());
    cfg.delivery = Some(runtime.notice_origin(None).unwrap());
    let policy = c.configure(cfg).unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    c.step().unwrap();
    let notice = c.0.store.next_execution_notice().unwrap().unwrap();
    assert_eq!(notice.state, "succeeded");
    assert_eq!(notice.policy_id, policy["id"]);
    assert!(
        notice
            .observation
            .as_deref()
            .unwrap()
            .contains("fixture-result")
    );
    runtime.lose_ack.store(true, Ordering::SeqCst);
    assert!(c.flush_notice().is_err());
    assert!(c.0.store.next_execution_notice().unwrap().is_some());
    assert!(c.flush_notice().unwrap());
    assert!(!c.flush_notice().unwrap());
    assert_eq!(runtime.accepted.lock().unwrap().len(), 1);
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    // Un fallo de entrega no es motivo para volver a enviar el efecto.
    assert!(!c.step().unwrap());
    let (silent, clock, _, reference) = setup();
    silent.configure(configuration(reference)).unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    silent.step().unwrap();
    assert!(silent.0.store.next_execution_notice().unwrap().is_none());
}
#[test]
fn notice_and_result_confirm_together_and_recovery_reports_uncertainty_once() {
    let (c, clock, runtime, reference) = setup();
    let mut cfg = configuration(reference);
    cfg.delivery = Some(runtime.notice_origin(None).unwrap());
    c.configure(cfg).unwrap();
    c.0.store.db.with_connection(|db| {db.execute_batch("CREATE TRIGGER refuse_notice BEFORE INSERT ON assignment_execution_notices BEGIN SELECT RAISE(ABORT,'fixture'); END;")?;Ok(())}).unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().is_err());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    assert!(c.0.store.next_execution_notice().unwrap().is_none());
    c.0.store
        .db
        .with_connection(|db| {
            db.execute_batch("DROP TRIGGER refuse_notice")?;
            Ok(())
        })
        .unwrap();
    c.0.store.recover_executions().unwrap();
    c.0.store.recover_executions().unwrap();
    let notice = c.0.store.next_execution_notice().unwrap().unwrap();
    assert_eq!(notice.state, "uncertain");
    assert_eq!(notice.code, "interrupted_after_dispatch");
    assert!(c.flush_notice().unwrap());
    assert!(!c.flush_notice().unwrap());
    clock.fetch_add(600, Ordering::SeqCst);
    assert!(!c.step().unwrap());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
}
#[test]
fn bot_unavailability_retains_results_without_stopping_authorized_future_occurrences() {
    let (c, clock, runtime, reference) = setup();
    let mut cfg = configuration(reference);
    cfg.delivery = Some(runtime.notice_origin(None).unwrap());
    c.configure(cfg).unwrap();
    runtime.notice_down.store(true, Ordering::SeqCst);
    for _ in 0..2 {
        clock.fetch_add(60, Ordering::SeqCst);
        c.step().unwrap();
        assert!(c.flush_notice().is_err());
    }
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 2);
    runtime.notice_down.store(false, Ordering::SeqCst);
    assert!(c.flush_notice().unwrap());
    assert!(c.flush_notice().unwrap());
    assert!(!c.flush_notice().unwrap());
    assert_eq!(runtime.accepted.lock().unwrap().len(), 2);
}

#[test]
fn scheduled_report_keeps_the_last_of_ten_records() {
    let (c, clock, runtime, reference) = setup();
    let mut cfg = configuration(reference);
    cfg.delivery = Some(runtime.notice_origin(None).unwrap());
    let rows: Vec<Value> = (1..=10)
        .map(|id| json!({"id":id,"message":format!("registro-{id}: {}", "x".repeat(5000))}))
        .collect();
    *runtime.response.lock().unwrap() = Some(json!({"status":"ok","data":rows}));
    c.configure(cfg).unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    c.step().unwrap();
    let notice = c.0.store.next_execution_notice().unwrap().unwrap();
    assert!(!notice.observation_truncated);
    assert!(notice.observation.unwrap().contains("registro-10"));
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
}

fn chat_tools(controller: &Controller, epoch: Option<i64>) -> Vec<gennie_mcp::Tool> {
    let controller = controller.clone();
    chat::tools(
        Arc::new(move || Ok(controller.clone())),
        Arc::new(move || {
            Ok(epoch.map(|epoch| crate::proposals::Origin {
                conversation_id: 3,
                epoch,
            }))
        }),
    )
}
fn chat_call(tools: &[gennie_mcp::Tool], name: &str, value: Value) -> Result<Value> {
    (tools
        .iter()
        .find(|t| t.definition["name"] == name)
        .unwrap()
        .call)(value)
}
fn chat_activation(reference: &Reference) -> Value {
    json!({"assignment":reference,"expected_policy_revision":0,"target":{"kind":"web","plugin_id":"fixture","function":"read","revision":1},"arguments":{"private":"NOT_IN_METADATA"}})
}
#[test]
fn chat_activation_schedules_delivers_once_and_pauses_without_ui() {
    let (controller, clock, runtime, reference) = setup();
    let tools = chat_tools(&controller, Some(1));
    let active = chat_call(
        &tools,
        "assignments_execution_activate",
        chat_activation(&reference),
    )
    .unwrap();
    assert_eq!(active["execution_activated"], true);
    assert_eq!(active["enabled"], true);
    assert_eq!(active["guide_authorized"], false);
    assert_eq!(active["next_at"], "2026-10-29T13:00:00Z");
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
    assert!(
        chat_call(
            &tools,
            "assignments_execution_activate",
            chat_activation(&reference)
        )
        .is_err()
    );
    let listed = chat_call(
        &tools,
        "assignments_execution_policies",
        json!({"assignment_id":reference.id}),
    )
    .unwrap();
    assert_eq!(listed["policies"][0]["delivers_here"], true);
    assert!(!listed.to_string().contains("NOT_IN_METADATA"));
    clock.store(
        schedule::epoch("2026-10-29T13:00:00Z").unwrap(),
        Ordering::SeqCst,
    );
    assert!(controller.step().unwrap());
    assert!(!controller.step().unwrap());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    controller.flush_notice().unwrap();
    assert_eq!(
        runtime.accepted.lock().unwrap()[0]
            .destination
            .conversation_id,
        3
    );
    let paused = chat_call(
        &tools,
        "assignments_execution_pause",
        json!({"assignment_id":reference.id,"policy_id":active["id"],"expected_revision":1}),
    )
    .unwrap();
    assert_eq!(paused["enabled"], false);
}
#[test]
fn chat_activation_rejects_forged_destinations_and_stale_sessions() {
    let (controller, _, runtime, reference) = setup();
    for epoch in [None, Some(2)] {
        assert!(
            chat_call(
                &chat_tools(&controller, epoch),
                "assignments_execution_activate",
                chat_activation(&reference)
            )
            .is_err()
        );
    }
    let mut forged = chat_activation(&reference);
    forged["delivery"] = json!({"conversation_id":999});
    assert!(
        chat_call(
            &chat_tools(&controller, Some(1)),
            "assignments_execution_activate",
            forged
        )
        .is_err()
    );
    assert_eq!(
        policies(&controller, reference.id)["policies"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
}
#[test]
fn chat_activation_cannot_bypass_document_changes_or_uncertain_effects() {
    let (controller, clock, runtime, reference) = setup();
    let tools = chat_tools(&controller, Some(1));
    let mut wrong = chat_activation(&reference);
    wrong["target"]["function"] = json!("write");
    assert!(chat_call(&tools, "assignments_execution_activate", wrong).is_err());
    let active = chat_call(
        &tools,
        "assignments_execution_activate",
        chat_activation(&reference),
    )
    .unwrap();
    runtime.uncertain.store(true, Ordering::SeqCst);
    clock.store(
        schedule::epoch("2026-10-29T13:00:00Z").unwrap(),
        Ordering::SeqCst,
    );
    assert!(controller.step().unwrap());
    let mut again = chat_activation(&reference);
    again["expected_policy_revision"] = active["revision"].clone();
    assert!(chat_call(&tools, "assignments_execution_activate", again).is_err());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    let record = controller.0.store.get(reference.id).unwrap();
    controller
        .0
        .store
        .update(reference.id, record.revision, record.document)
        .unwrap();
    assert!(
        chat_call(
            &tools,
            "assignments_execution_activate",
            chat_activation(&reference)
        )
        .is_err()
    );
}

#[test]
fn chat_follow_up_defaults_to_decisions_and_keeps_the_saved_permission() {
    let (controller, clock, runtime, mut reference) = setup();
    let mut document = controller.0.store.get(reference.id).unwrap().document;
    document.follow_up = Some(crate::FollowUpPolicy {
        scope: "Cambios en una lista ficticia".into(),
        signals: vec!["Investigaciones pendientes".into()],
        decision_guidance: "Ofrece ayuda con un siguiente paso concreto".into(),
        recontact_interval_minutes: None,
        action_scope: None,
    });
    reference.revision = controller
        .0
        .store
        .update(reference.id, reference.revision, document)
        .unwrap()
        .revision;
    runtime.guide_ready.store(false, Ordering::SeqCst);
    let tools = chat_tools(&controller, Some(1));
    let activate = |revision| {
        let mut input = chat_activation(&reference);
        input["expected_policy_revision"] = revision;
        chat_call(&tools, "assignments_execution_activate", input).unwrap()
    };
    let policy = activate(json!(0));
    assert_eq!(policy["guide_authorized"], true);
    assert_eq!(policy["configuration"]["contextual_notice"], true);
    assert_eq!(policy["configuration"]["trigger"], "preparation");
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);

    let rescheduled = activate(policy["revision"].clone());
    assert_eq!(rescheduled["id"], policy["id"]);
    assert_eq!(rescheduled["guide_authorized"], true);
    let listed = chat_call(
        &tools,
        "assignments_execution_policies",
        json!({"assignment_id": reference.id}),
    )
    .unwrap();
    assert_eq!(listed["policies"][0]["guide_authorized"], true);
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(controller.step().unwrap());
    let notice = controller.0.store.next_execution_notice().unwrap().unwrap();
    assert!(notice.guidance.as_ref().unwrap().use_remote_guide);
    assert!(
        controller
            .0
            .store
            .contextual_notice_permitted(notice.run_id, &notice.destination)
            .unwrap()
    );

    let revoked = controller.request(json!({"action":"revoke_guide","policy_id":policy["id"],"expected_revision":rescheduled["revision"]})).unwrap();
    runtime.guide_ready.store(true, Ordering::SeqCst);
    let resumed = activate(revoked["revision"].clone());
    assert_eq!(resumed["guide_authorized"], false);
    assert_eq!(resumed["configuration"]["contextual_notice"], false);
    assert!(
        !controller
            .0
            .store
            .contextual_notice_permitted(notice.run_id, &notice.destination)
            .unwrap()
    );

    let mut config = configuration(reference.clone());
    config.expected_policy_revision = resumed["revision"].as_u64().unwrap() as u32;
    config.contextual_notice = true;
    config.delivery = Some(notice.destination.clone());
    let authorized = controller.configure(config).unwrap();
    let mut other_source = chat_activation(&reference);
    other_source["expected_policy_revision"] = authorized["revision"].clone();
    other_source["arguments"] = json!({"list":"otra lista ficticia"});
    let changed = chat_call(&tools, "assignments_execution_activate", other_source).unwrap();
    assert_eq!(changed["guide_authorized"], false);
}

#[test]
fn preparation_delivers_contextual_history_to_its_bot_without_remote_guide() {
    let (controller, clock, runtime, reference) = setup();
    let mut row = controller.0.store.get(reference.id).unwrap();
    row.document.follow_up = Some(crate::FollowUpPolicy {
        scope: "Fuente ficticia".into(),
        signals: vec!["Tareas nuevas".into()],
        decision_guidance: "Pregunta solo por una novedad útil".into(),
        recontact_interval_minutes: Some(17),
        action_scope: None,
    });
    row.document.applications = vec![crate::Application {
        name: "Fuente de recordatorios ficticia".into(),
        kind: crate::AppKind::Web,
        url: Some("https://example.test".into()),
        plugin_available: false,
        manual_required: false,
    }];
    let row = controller
        .0
        .store
        .update(reference.id, row.revision, row.document)
        .unwrap();
    let mut configuration = configuration(reference);
    configuration.assignment.revision = row.revision;
    runtime.guide_ready.store(false, Ordering::SeqCst);
    let destination = runtime.notice_origin(None).unwrap();
    configuration.delivery = Some(destination.clone());
    let saved_locally = controller.configure(configuration.clone()).unwrap();
    configuration.expected_policy_revision = saved_locally["revision"].as_u64().unwrap() as u32;
    let policy = controller.configure_from_chat(configuration).unwrap();
    runtime.busy_preparing.store(true, Ordering::SeqCst);
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(controller.step().unwrap());
    assert!(!controller.flush_notice().unwrap());
    assert_eq!(
        runs(&controller, policy["id"].as_str().unwrap())["runs"][0]["code"],
        "target_busy"
    );
    runtime.busy_preparing.store(false, Ordering::SeqCst);
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(controller.step().unwrap());
    let notice = controller.0.store.next_execution_notice().unwrap().unwrap();
    let guidance = notice.guidance.unwrap();
    assert!(!guidance.use_remote_guide);
    assert_eq!(guidance.recontact_interval_minutes, Some(17));
    assert!(
        controller
            .0
            .store
            .contextual_notice_permitted(notice.run_id, &destination)
            .unwrap()
    );
    let timeline = controller
        .request(json!({"action":"proactivity_activity"}))
        .unwrap();
    assert_eq!(timeline["reviews"][0]["id"], notice.run_id);
    assert_eq!(timeline["reviews"][0]["state"], "succeeded");
    assert_eq!(
        timeline["reviews"][0]["source"],
        "Fuente de recordatorios ficticia"
    );
    assert!(timeline["guide"].as_array().unwrap().is_empty());
}

#[test]
fn preparation_tracks_empty_baseline_changes_and_inactivity_from_complete_reads() {
    let (controller, clock, runtime, reference) = setup();
    let mut row = controller.0.store.get(reference.id).unwrap();
    row.document.follow_up = Some(crate::FollowUpPolicy {
        scope: "Listas de prueba".into(),
        signals: vec!["Cambios en elementos".into()],
        decision_guidance: "Usa las observaciones guardadas".into(),
        recontact_interval_minutes: None,
        action_scope: None,
    });
    let row = controller
        .0
        .store
        .update(row.id, row.revision, row.document)
        .unwrap();
    let mut config = configuration(reference);
    config.assignment.revision = row.revision;
    config.delivery = Some(runtime.notice_origin(None).unwrap());
    controller.configure_from_chat(config).unwrap();

    let observe = |rows: Value, truncated: bool| -> Value {
        *runtime.response.lock().unwrap() = Some(json!({
            "status":"ok", "truncated":truncated,
            "tracking":{"collection":"tasks", "key":"title", "identity":"visible"},
            "data":{"tasks":[{"item":"Bandeja", "data":rows}]}
        }));
        clock.fetch_add(60, Ordering::SeqCst);
        assert!(controller.step().unwrap());
        let notice = controller.0.store.next_execution_notice().unwrap().unwrap();
        controller.0.store.accept_execution_notice(&notice).unwrap();
        let data: Value = serde_json::from_str(&notice.observation.unwrap()).unwrap();
        data["follow_up_comparison"].clone()
    };
    assert_eq!(observe(json!([]), false)["baseline"], true);
    let first =
        json!([{"title":"Una tarea", "notes":null}, {"title":"Duplicada"}, {"title":"Duplicada"}]);
    let appeared = observe(first.clone(), false);
    assert_eq!(appeared["items"][0]["state"], "appeared");
    assert_eq!(appeared["ambiguous"][0]["key"], "Duplicada");
    assert!(observe(json!([]), true).is_null());
    let unchanged = observe(first, false);
    assert_eq!(unchanged["items"][0]["state"], "unchanged");
    assert_eq!(
        unchanged["items"][0]["unchanged_since"],
        appeared["items"][0]["unchanged_since"]
    );
    let changed = observe(
        json!([{"title":"Una tarea", "notes":"Descripción"}, {"title":"Duplicada"}]),
        false,
    );
    assert_eq!(changed["items"][0]["state"], "baseline");
    assert_eq!(changed["items"][1]["state"], "changed");
    assert_ne!(
        changed["items"][1]["unchanged_since"],
        appeared["items"][0]["unchanged_since"]
    );
    assert_eq!(
        observe(json!([]), false)["absent"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

fn monitoring_document(c: &Controller, reference: &Reference, condition: Value) -> Value {
    let mut document = serde_json::to_value(c.0.store.get(reference.id).unwrap().document).unwrap();
    document["kind"] = json!("goal");
    document["recurrence"] = Value::Null;
    document["monitoring"] = json!({
        "version":"v1",
        "source":{"name":"Fuente de prueba","scope":"Consultar solo este dato","identity_field":"id","arguments":{"list":"fixture"}},
        "conditions":[condition],
        "options":["record"],
        "destination":"chat",
        "share_with_guide":[]
    });
    document
}

fn deadline() -> Value {
    json!({"kind":"deadline","due_at_field":"due_at","status_field":"status","pending_value":"pending"})
}

fn reference_of(saved: &crate::Record) -> Reference {
    Reference {
        id: saved.id,
        instance_id: saved.instance_id.clone(),
        revision: saved.revision,
    }
}

#[test]
fn monitoring_mcp_registers_clock_change_and_semantic_contracts_without_inference() {
    let (c, _, runtime, reference) = setup();
    let tools = crate::tools(c.0.store.clone());
    let due = monitoring_document(&c, &reference, deadline());
    let mut message = monitoring_document(
        &c,
        &reference,
        json!({
            "kind":"important_message","body_field":"body","criteria":"Solicitudes que requieren una respuesta hoy"
        }),
    );
    message["monitoring"]["share_with_guide"] = json!(["body"]);
    message["monitoring"]["guide_provider"] = json!("openai_decisions");
    message["monitoring"]["options"] = json!(["record", "notify_template", "escalate"]);
    let changed = monitoring_document(&c, &reference, json!({"kind":"changed","field":"status"}));
    for (key, document) in [
        ("deadline", &due),
        ("message", &message),
        ("changed", &changed),
    ] {
        let saved = chat_call(
            &tools,
            "assignments_create",
            json!({"request_key":key,"document":document}),
        )
        .unwrap();
        assert_eq!(
            saved["assignment"]["document"]["monitoring"],
            document["monitoring"]
        );
        assert_eq!(saved["execution_enabled"], false);
    }
    for (index, (pointer, bad)) in [
        ("/monitoring/version", json!("v2")),
        ("/monitoring/share_with_guide", json!(["due_at"])),
        ("/monitoring/source/scope", json!("Todas las listas")),
        ("/monitoring/source/arguments", json!(["fixture"])),
        ("/preparation/interval_minutes", Value::Null),
    ]
    .into_iter()
    .enumerate()
    {
        let mut document = due.clone();
        *document.pointer_mut(pointer).unwrap() = bad;
        assert!(
            chat_call(
                &tools,
                "assignments_create",
                json!({"request_key":format!("invalid-{index}"),"document":document})
            )
            .is_err()
        );
    }
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
    assert!(runtime.accepted.lock().unwrap().is_empty());
}

#[test]
fn pending_monitoring_proposal_preserves_agreed_activation_and_human_resolution() {
    let (c, _, runtime, reference) = setup();
    let store = &c.0.store;
    let origin = crate::proposals::Origin {
        conversation_id: 3,
        epoch: 1,
    };
    let mut base = monitoring_document(&c, &reference, deadline());
    let method = base.as_object_mut().unwrap().remove("method").unwrap();
    let registered = store
        .update(
            reference.id,
            reference.revision,
            serde_json::from_value(base.clone()).unwrap(),
        )
        .unwrap();
    let mut begin = crate::proposals::Begin {
        request_key: "expansion".into(),
        assignments: vec![reference_of(&registered)],
        origin: origin.clone(),
        instructions: "Propón añadir otra lista".into(),
        use_guide: false,
    };
    assert!(
        store
            .begin_review(begin.clone())
            .unwrap_err()
            .to_string()
            .contains("Vincula primero")
    );
    base["method"] = method;
    let records = crate::tools_with_origin(
        store.clone(),
        Arc::new(move || {
            Ok(Some(crate::proposals::Origin {
                conversation_id: 3,
                epoch: 1,
            }))
        }),
    );
    let linked = chat_call(
        &records,
        "assignments_update",
        json!({"id":registered.id,"expected_revision":registered.revision,"document":base}),
    )
    .unwrap();
    begin.assignments[0].revision = linked["assignment"]["revision"].as_u64().unwrap() as u32;
    let review = store.begin_review(begin.clone()).unwrap();
    let review_id = review["id"].as_str().unwrap();
    let mut expansion = base.clone();
    expansion["monitoring"]["source"]["scope"] = json!("Consultar también la lista secundaria");
    expansion["monitoring"]["source"]["arguments"] = json!({"list":"both"});
    expansion["authorization"]["scope"] = expansion["monitoring"]["source"]["scope"].clone();
    let candidate = crate::proposals::Candidate {
        assignment_id: reference.id,
        title: "Segunda lista".into(),
        rationale: "Incluir otras tareas".into(),
        expected_benefit: "Consultar las dos listas".into(),
        related_ids: vec![],
        questions: vec![],
        document: Some(serde_json::from_value(expansion.clone()).unwrap()),
    };
    let no_guide: crate::proposals::GuideEvaluator =
        Arc::new(|_, _| panic!("La revisión es local"));
    let result = store
        .submit_proposals(None, review_id, &origin, vec![candidate], &no_guide)
        .unwrap();
    let proposal = result["proposals"][0]["id"].as_i64().unwrap();
    assert!(chat_call(&records, "assignments_update", json!({"id":registered.id,"expected_revision":begin.assignments[0].revision,"document":expansion})).is_err());
    let mut args = chat_activation(&begin.assignments[0]);
    args["trigger"] = json!("preparation");
    args["arguments"] = json!({"list":"fixture"});
    let receipt = chat_call(
        &chat_tools(&c, Some(1)),
        "assignments_execution_activate",
        args,
    )
    .unwrap();
    assert_eq!(
        receipt["configuration"]["arguments"],
        json!({"list":"fixture"})
    );
    assert_eq!(receipt["state"], "active");
    assert_eq!(
        store.review_for_bot(review_id, &origin).unwrap()["proposals"][0]["resolution"],
        "pending"
    );
    assert_eq!(
        store.review_for_bot(review_id, &origin).unwrap()["current"],
        true
    );
    let resolved = store.resolve_proposal(proposal, true).unwrap();
    assert_eq!(resolved["resolution"], "applied");
    assert_eq!(store.resolve_proposal(proposal, true).unwrap(), resolved);
    assert!(store.resolve_proposal(proposal, false).is_err());
    assert_eq!(policies(&c, reference.id)["policies"][0]["current"], false);
    assert_eq!(
        store
            .get(reference.id)
            .unwrap()
            .document
            .monitoring
            .unwrap()
            .source
            .arguments,
        json!({"list":"both"})
    );
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn monitoring_authorizes_fields_without_choosing_a_provider_in_the_plan() {
    let (c, _, _, reference) = setup();
    let mut plan = monitoring_document(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Revisar lo urgente"}),
    );
    plan["monitoring"]["share_with_guide"] = json!(["body"]);
    let document: crate::Document = serde_json::from_value(plan).unwrap();
    let created =
        c.0.store
            .create("new-without-provider", document.clone())
            .unwrap();
    let stored = created.document.monitoring.unwrap();
    assert!(stored.guide_authorized());
    assert_eq!(stored.guide_provider, None);

    let mut legacy = document.clone();
    legacy.monitoring.as_mut().unwrap().guide_provider =
        Some(crate::monitoring::GuideProvider::Jev);
    let legacy =
        c.0.store
            .update(reference.id, reference.revision, legacy)
            .unwrap();
    assert!(
        document
            .monitoring
            .as_ref()
            .unwrap()
            .validate_provider_change(legacy.document.monitoring.as_ref())
            .is_err()
    );
    let saved =
        c.0.store
            .update(legacy.id, legacy.revision, document)
            .unwrap();
    assert!(saved.document.monitoring.unwrap().guide_authorized());
}

#[test]
fn chat_reports_insufficient_web_coverage_before_activating_message_monitoring() {
    let (c, _, runtime, reference) = setup();
    let document = monitoring_document(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Confirmar lo urgente"}),
    );
    let saved =
        c.0.store
            .update(
                reference.id,
                reference.revision,
                serde_json::from_value(document).unwrap(),
            )
            .unwrap();
    let reference = reference_of(&saved);
    runtime.source_fields.lock().unwrap().push("body".into());
    let mut input = chat_activation(&reference);
    input["trigger"] = json!("preparation");
    input["arguments"] = json!({"list":"fixture"});
    let tools = chat_tools(&c, Some(1));
    for key in [None, Some("other".into())] {
        *runtime.complete_identity.lock().unwrap() = key;
        let error = chat_call(&tools, "assignments_execution_activate", input.clone()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("cobertura completa del ámbito acordado e identidad estable por id"),
            "{error}"
        );
        assert_eq!(policies(&c, reference.id)["policies"], json!([]));
    }
    *runtime.complete_identity.lock().unwrap() = Some("id".into());
    let receipt = chat_call(&tools, "assignments_execution_activate", input).unwrap();
    assert_eq!(receipt["execution_activated"], true);
    assert_eq!(receipt["processing"], "observing");
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);
}

#[test]
fn monitoring_activation_checks_source_scope_destination_and_returns_schedule_status() {
    let (c, clock, runtime, reference) = setup();
    let mut document = monitoring_document(&c, &reference, deadline());
    document["follow_up"] = json!({"scope":"Solo datos de prueba","signals":[],"decision_guidance":"Avisar si hace falta"});
    let saved =
        c.0.store
            .update(
                reference.id,
                reference.revision,
                serde_json::from_value(document).unwrap(),
            )
            .unwrap();
    let reference = reference_of(&saved);
    let mut cfg = configuration(reference.clone());
    cfg.arguments = json!({"list":"fixture"});
    let err = c
        .request(json!({"action":"configure","configuration":cfg}))
        .unwrap_err();
    assert!(err.to_string().contains("destino guardado"));
    cfg.delivery = Some(runtime.notice_origin(None).unwrap());
    cfg.contextual_notice = true;
    assert!(
        c.request(json!({"action":"configure","configuration":cfg}))
            .is_err()
    );
    cfg.contextual_notice = false;
    cfg.arguments = json!({"list":"outside"});
    assert!(
        c.request(json!({"action":"configure","configuration":cfg}))
            .unwrap_err()
            .to_string()
            .contains("ámbito guardado")
    );
    cfg.arguments = json!({"list":"fixture"});
    runtime
        .source_fields
        .lock()
        .unwrap()
        .retain(|field| field != "due_at");
    let mut input = chat_activation(&reference);
    input["trigger"] = json!("preparation");
    input["arguments"] = cfg.arguments.clone();
    let tools = chat_tools(&c, Some(1));
    let err = chat_call(&tools, "assignments_execution_activate", input.clone()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Campos requeridos que la fuente no ofrece: due_at"
    );
    assert_eq!(policies(&c, reference.id)["policies"], json!([]));
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);

    runtime.source_fields.lock().unwrap().push("due_at".into());
    cfg.enabled = false;
    let saved_by_card = c
        .request(json!({"action":"configure","configuration":cfg}))
        .unwrap();
    assert_eq!(saved_by_card["state"], "paused");
    input["expected_policy_revision"] = saved_by_card["revision"].clone();
    let receipt = chat_call(&tools, "assignments_execution_activate", input).unwrap();
    assert_eq!(receipt["execution_activated"], true);
    assert_eq!(receipt["plan_version"], "v1");
    assert_eq!(receipt["processing"], "observing");
    assert_eq!(receipt["next_at"], "2026-10-29T12:01:00Z");
    assert_eq!(receipt["last_review_at"], Value::Null);
    assert_eq!(receipt["configuration"]["delivery"]["conversation_id"], 3);
    assert!(receipt["configuration"].get("chat_follow_up").is_none());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 0);

    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let result = chat_call(
        &tools,
        "assignments_execution_policies",
        json!({"assignment_id":reference.id}),
    )
    .unwrap();
    assert!(result["policies"][0]["last_review_at"].is_string());
    assert_eq!(result["policies"][0]["next_at"], "2026-10-29T12:02:00Z");
    assert_eq!(result["policies"][0]["last_attempt"]["state"], "succeeded");
    assert!(c.0.store.next_execution_notice().unwrap().is_none());
    assert_eq!(
        runs(&c, receipt["id"].as_str().unwrap())["runs"][0]["has_output"],
        true
    );

    clock.fetch_add(60, Ordering::SeqCst);
    runtime.destination_lost.store(true, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let policy = &policies(&c, reference.id)["policies"][0];
    assert_eq!(policy["state"], "active");
    assert_eq!(policy["next_at"], "2026-10-29T12:03:00Z");
    assert_eq!(policy["last_attempt"]["code"], "observation_recorded");
    assert_eq!(policy["block_reason"], Value::Null);
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 2);
}

#[test]
fn historical_copy_reopens_lists_receipts_and_pauses_without_new_monitoring() {
    let old_db = Database::memory().unwrap();
    let migrations = AssignmentsModule.migrations();
    old_db.migrate("events", &migrations[..9]).unwrap();
    let (c, clock, runtime, reference) = setup_with(old_db);
    let receipt = chat_call(
        &chat_tools(&c, Some(1)),
        "assignments_execution_activate",
        chat_activation(&reference),
    )
    .unwrap();
    let id = receipt["id"].as_str().unwrap();
    clock.store(
        schedule::epoch("2026-10-29T13:00:00Z").unwrap(),
        Ordering::SeqCst,
    );
    assert!(c.step().unwrap());
    let legacy_run = runs(&c, id)["runs"][0]["id"].as_i64().unwrap();
    let legacy_receipt = c.0.store.execution_run_details(legacy_run).unwrap();
    let legacy_notice = c.0.store.next_execution_notice().unwrap().unwrap();
    assert!(legacy_notice.guidance.is_none());
    let path = std::env::temp_dir().join(format!(
        "gennie-legacy-monitoring-{}-{}.sqlite",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    c.0.store
        .db
        .with_connection(|db| {
            db.execute("VACUUM INTO ?1", [path.to_str().unwrap()])?;
            Ok(())
        })
        .unwrap();

    let db = Database::open(&path, 50).unwrap();
    db.migrate("events", migrations).unwrap();
    let reopened = Controller::view(Store::new(db.clone()), runtime.clone());
    let old_document = reopened.0.store.get(reference.id).unwrap().document;
    assert!(old_document.monitoring.is_none());
    let listed = policies(&reopened, reference.id);
    assert_eq!(listed["policies"][0]["state"], "active");
    assert_eq!(listed["policies"][0]["plan_version"], Value::Null);
    assert_eq!(
        listed["policies"][0]["configuration"]["assignment"]["document"].get("monitoring"),
        None
    );
    assert_eq!(
        reopened.0.store.execution_run_details(legacy_run).unwrap(),
        legacy_receipt
    );
    assert_eq!(
        reopened.0.store.next_execution_notice().unwrap().unwrap(),
        legacy_notice
    );
    let paused = chat_call(&chat_tools(&reopened,Some(1)),"assignments_execution_pause",
        json!({"assignment_id":reference.id,"policy_id":id,"expected_revision":receipt["revision"]})).unwrap();
    assert_eq!(paused["state"], "paused");
    assert_eq!(paused["next_at"], Value::Null);
    assert_eq!(paused["plan_version"], Value::Null);
    assert!(!reopened.step().unwrap());
    assert_eq!(runtime.effects.load(Ordering::SeqCst), 1);
    db.close().unwrap();
    let db = Database::open(&path, 50).unwrap();
    assert_eq!(
        Store::new(db.clone())
            .execution_policies(reference.id)
            .unwrap()["policies"][0]["state"],
        "paused"
    );
    db.close().unwrap();
    std::fs::remove_file(path).unwrap();
}

#[path = "monitoring_tests.rs"]
mod monitoring_tests;
