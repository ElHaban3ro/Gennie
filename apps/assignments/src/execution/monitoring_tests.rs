use super::*;
use observations::{Batch, Coverage, Identity, Observation};
use std::{collections::BTreeMap, path::PathBuf, time::Instant};

#[path = "proactivity_simulation.rs"]
mod proactivity_simulation;

fn activate(c: &Controller, reference: &Reference, condition: Value, share: &[&str]) -> Value {
    activate_conditions(c, reference, vec![condition], share)
}

fn activate_conditions(
    c: &Controller,
    reference: &Reference,
    conditions: Vec<Value>,
    share: &[&str],
) -> Value {
    let mut document = monitoring_document(c, reference, conditions[0].clone());
    document["monitoring"]["conditions"] = json!(conditions);
    activate_document(c, reference, document, share)
}
fn activate_document(
    c: &Controller,
    reference: &Reference,
    mut document: Value,
    share: &[&str],
) -> Value {
    document["monitoring"]["share_with_guide"] = json!(share);
    if !share.is_empty() && document["monitoring"]["guide_provider"].is_null() {
        document["monitoring"]["guide_provider"] = json!("jev");
    }
    let saved =
        c.0.store
            .update(
                reference.id,
                reference.revision,
                serde_json::from_value(document).unwrap(),
            )
            .unwrap();
    let mut input = chat_activation(&reference_of(&saved));
    input["trigger"] = json!("preparation");
    input["arguments"] = json!({"list":"fixture"});
    chat_call(
        &chat_tools(c, Some(1)),
        "assignments_execution_activate",
        input,
    )
    .unwrap()
}

fn record(id: &str, fields: Value) -> Observation {
    Observation {
        identity: Some(id.into()),
        fields: serde_json::from_value::<BTreeMap<String, Value>>(fields).unwrap(),
    }
}

fn feed(
    runtime: &Fake,
    cursor: Option<&str>,
    coverage: Coverage,
    identity: Identity,
    rows: Vec<Observation>,
) {
    let version = matches!(coverage, Coverage::Page { .. }).then(|| "snapshot-1".into());
    runtime.observation_pages.lock().unwrap().push_back((
        cursor.map(str::to_owned),
        Batch {
            coverage,
            identity,
            version,
            rows,
        },
    ));
}

fn tick(c: &Controller, clock: &AtomicI64, id: &str) -> Value {
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let run = runs(c, id)["runs"][0]["id"].as_i64().unwrap();
    c.0.store.execution_run_details(run).unwrap()
}

fn event_count(c: &Controller) -> i64 {
    c.0.store
        .db
        .with_connection(|db| {
            Ok(db.query_row(
                "SELECT count(*) FROM assignment_monitoring_events",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap()
}

struct CopyFixture {
    root: PathBuf,
}
impl CopyFixture {
    fn from(c: &Controller, name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "gennie-monitoring-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        c.0.store
            .db
            .with_connection(|db| {
                db.execute(
                    "VACUUM INTO ?1",
                    [root.join("fixture.sqlite").to_str().unwrap()],
                )?;
                Ok(())
            })
            .unwrap();
        Self { root }
    }
    fn open(&self) -> Store {
        Store::new(Database::open(&self.root.join("fixture.sqlite"), 50).unwrap())
    }
}
impl Drop for CopyFixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn incremental_monitoring_confirms_cursor_and_novelties_together_and_resumes_after_reopen() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let receipt = activate(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Revisar mensajes ficticios"}),
        &["body"],
    );
    let id = receipt["id"].as_str().unwrap();
    let page = |requested, next: &str, rows| {
        feed(
            &fake,
            requested,
            Coverage::Delta { next: next.into() },
            Identity::Stable,
            rows,
        )
    };
    let first = || vec![record("new", json!({"body":"Nuevo ficticio"}))];
    page(
        None,
        "stream:1",
        vec![record("baseline", json!({"body":"Histórico ficticio"}))],
    );
    assert_eq!(tick(&c, &clock, id)["output"]["semantic"], 0);
    feed(
        &fake,
        Some("stream:1"),
        Coverage::Incomplete,
        Identity::Approximate,
        vec![],
    );
    assert_eq!(tick(&c, &clock, id)["code"], "reading_incomplete");
    page(Some("stream:1"), "stream:2", first());
    c.0.store
        .db
        .with_connection(|db| {
            db.execute_batch(
                "CREATE TRIGGER fail_feed_commit BEFORE INSERT ON assignment_monitoring_progress
            BEGIN SELECT RAISE(ABORT,'fixture'); END;",
            )?;
            Ok(())
        })
        .unwrap();
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().is_err());
    assert_eq!(event_count(&c), 0);
    c.0.store
        .db
        .with_connection(|db| {
            db.execute_batch("DROP TRIGGER fail_feed_commit")?;
            Ok(())
        })
        .unwrap();
    let copy = CopyFixture::from(&c, "incremental-monitoring");
    let store = copy.open();
    store.recover_executions().unwrap();
    let mut resumed = Controller::view(store, fake.clone());
    let time = clock.clone();
    let control = Arc::get_mut(&mut resumed.0).unwrap();
    control.runner_active = true;
    control.clock = Arc::new(move || time.load(Ordering::SeqCst));
    page(Some("stream:1"), "stream:2", first());
    let recorded = tick(&resumed, &clock, id);
    assert_eq!(
        recorded["output"],
        json!({
            "coverage":"delta","identity":"stable","baseline":false,"received":1,"semantic":1
        })
    );
    assert_eq!(recorded["monitoring_usage"]["guide"]["pending"], 1);
    page(Some("stream:2"), "stream:3", first());
    assert_eq!(tick(&resumed, &clock, id)["output"]["semantic"], 0);
    page(Some("stream:3"), "stream:3", vec![]);
    assert_eq!(tick(&resumed, &clock, id)["output"]["received"], 0);
    assert_eq!(event_count(&resumed), 1);
}

#[test]
fn monitoring_baseline_repeats_changes_absences_and_ambiguous_identities() {
    let (c, clock, fake, reference) = setup();
    let receipt = activate(
        &c,
        &reference,
        json!({"kind":"changed","field":"status"}),
        &[],
    );
    let id = receipt["id"].as_str().unwrap();
    let stable = Identity::Stable;
    let snapshot = |entries: &[(&str, &str)]| {
        feed(
            &fake,
            None,
            Coverage::Complete,
            stable,
            entries
                .iter()
                .map(|(id, status)| record(id, json!({"status":status})))
                .collect(),
        );
        tick(&c, &clock, id)["output"].clone()
    };
    assert_eq!(snapshot(&[("a", "open"), ("b", "open")])["baseline"], true);
    assert_eq!(snapshot(&[("a", "open"), ("b", "open")])["unchanged"], 2);
    assert_eq!(event_count(&c), 0);
    let diff = snapshot(&[("a", "closed"), ("c", "open")]);
    assert_eq!(
        (
            diff["appeared"].as_i64(),
            diff["changed"].as_i64(),
            diff["absent"].as_i64()
        ),
        (Some(1), Some(1), Some(1))
    );
    assert_eq!(snapshot(&[("a", "closed"), ("c", "open")])["unchanged"], 2);
    assert_eq!(event_count(&c), 4); // cambio general y de la condición, alta y ausencia.
    let ambiguous = snapshot(&[("a", "closed"), ("a", "open")]);
    assert_eq!(ambiguous["ambiguous"], 1);
    assert_eq!(ambiguous["absent"], 0);
    for rows in [
        vec![record("visible-old", json!({"status":"open"}))],
        vec![
            record("visible-moved", json!({"status":"closed"})),
            record("visible-moved", json!({"status":"open"})),
        ],
        vec![record("visible-renamed", json!({"status":"closed"}))],
    ] {
        feed(&fake, None, Coverage::Complete, Identity::Approximate, rows);
        let summary = &tick(&c, &clock, id)["output"];
        assert_eq!(summary["identity"], "approximate");
        assert_eq!(summary["appeared"], 0);
        assert_eq!(summary["changed"], 0);
        assert_eq!(summary["absent"], 0);
    }
    assert_eq!(event_count(&c), 4);
}

#[test]
fn paged_monitoring_evaluates_a_changed_thread_with_its_full_body() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let receipt = activate(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Detectar acciones requeridas"}),
        &["body"],
    );
    let id = receipt["id"].as_str().unwrap();
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![record("hilo", json!({"body":"Aviso anterior"}))],
    );
    assert_eq!(tick(&c, &clock, id)["output"]["semantic"], 0);
    let body = format!(
        "{} Los proyectos se eliminarán. Exporta los archivos antes del plazo.",
        "x".repeat(11000)
    );
    feed(
        &fake,
        None,
        Coverage::Page {
            next: Some("p2".into()),
        },
        Identity::Stable,
        vec![record("hilo", json!({"body":body}))],
    );
    assert_eq!(tick(&c, &clock, id)["code"], "page_recorded");
    assert_eq!(event_count(&c), 0);
    feed(
        &fake,
        Some("p2"),
        Coverage::Page { next: None },
        Identity::Stable,
        vec![],
    );
    assert_eq!(tick(&c, &clock, id)["output"]["semantic"], 1);
    c.0.store
        .db
        .with_connection(|db| {
            let context: String = db.query_row(
                "SELECT context FROM assignment_monitoring_work WHERE stage='evaluation'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(serde_json::from_str::<Value>(&context)?["body"], body);
            Ok(())
        })
        .unwrap();
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![record("hilo", json!({"body":body}))],
    );
    assert_eq!(tick(&c, &clock, id)["output"]["semantic"], 0);
}

#[test]
fn monitoring_paged_read_resumes_after_source_unavailability_interruption_and_copy() {
    let (c, clock, fake, reference) = setup();
    let receipt = activate(
        &c,
        &reference,
        json!({"kind":"changed","field":"status"}),
        &[],
    );
    let id = receipt["id"].as_str().unwrap();
    let page = |next: Option<&str>| Coverage::Page {
        next: next.map(str::to_owned),
    };
    feed(
        &fake,
        None,
        page(Some("p2")),
        Identity::Stable,
        vec![record("a", json!({"status":"open"}))],
    );
    assert_eq!(tick(&c, &clock, id)["code"], "page_recorded");
    fake.busy_preparing.store(true, Ordering::SeqCst);
    assert_eq!(tick(&c, &clock, id)["code"], "target_busy");
    fake.busy_preparing.store(false, Ordering::SeqCst);
    fake.unavailable_preparing.store(true, Ordering::SeqCst);
    assert_eq!(tick(&c, &clock, id)["code"], "preflight_unavailable");
    fake.unavailable_preparing.store(false, Ordering::SeqCst);
    feed(
        &fake,
        Some("p2"),
        Coverage::Incomplete,
        Identity::Stable,
        vec![record("bad", json!({}))],
    );
    assert_eq!(tick(&c, &clock, id)["code"], "reading_incomplete");

    c.0.store
        .db
        .with_connection(|db| {
            db.execute_batch(
                "CREATE TRIGGER fail_observation_receipt BEFORE UPDATE ON assignment_execution_runs
            WHEN NEW.code='observation_recorded' BEGIN SELECT RAISE(ABORT,'fixture'); END;",
            )?;
            Ok(())
        })
        .unwrap();
    feed(
        &fake,
        Some("p2"),
        page(None),
        Identity::Stable,
        vec![record("b", json!({"status":"open"}))],
    );
    clock.fetch_add(60, Ordering::SeqCst);
    assert!(c.step().is_err());
    assert_eq!(event_count(&c), 0);
    let run = runs(&c, id)["runs"][0]["id"].as_i64().unwrap();
    c.0.store
        .db
        .with_connection(|db| {
            db.execute_batch("DROP TRIGGER fail_observation_receipt")?;
            Ok(())
        })
        .unwrap();
    let fixture = CopyFixture::from(&c, "pagination");
    let store = fixture.open();
    store.recover_executions().unwrap();
    assert_eq!(
        store.execution_run_details(run).unwrap()["code"],
        "interrupted_read"
    );
    let mut resumed = Controller::view(store, fake.clone());
    let time = clock.clone();
    let control = Arc::get_mut(&mut resumed.0).unwrap();
    control.runner_active = true;
    control.clock = Arc::new(move || time.load(Ordering::SeqCst));

    feed(
        &fake,
        Some("p2"),
        page(None),
        Identity::Stable,
        vec![record("b", json!({"status":"open"}))],
    );
    assert_eq!(tick(&resumed, &clock, id)["output"]["baseline"], true);
    assert_eq!(event_count(&resumed), 0);
    feed(
        &fake,
        None,
        page(Some("p2")),
        Identity::Stable,
        vec![record("a", json!({"status":"closed"}))],
    );
    assert_eq!(tick(&resumed, &clock, id)["code"], "page_recorded");
    feed(
        &fake,
        Some("p2"),
        page(None),
        Identity::Stable,
        vec![record("b", json!({"status":"open"}))],
    );
    assert_eq!(tick(&resumed, &clock, id)["output"]["changed"], 1);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![
            record("a", json!({"status":"closed"})),
            record("b", json!({"status":"open"})),
        ],
    );
    assert_eq!(tick(&resumed, &clock, id)["output"]["unchanged"], 2);
    assert_eq!(event_count(&resumed), 2);
    assert!(fake.observation_pages.lock().unwrap().is_empty());
}

struct SlowProcessor {
    expected: String,
    entered: mpsc::Sender<()>,
    resume: Mutex<mpsc::Receiver<()>>,
}
impl work::Processor for SlowProcessor {
    fn process(&self, job: &work::Job, stopping: &AtomicBool) -> work::Processing {
        work::Processing {
            result: self.process_job(job, stopping),
            decision_activity: (job.stage == work::Stage::Evaluation).then(|| {
                json!({
                    "provider":"openrouter","model":"typesafe/jev-1.14","status":"chosen",
                    "usage":{"input_tokens":42,"output_tokens":0,"cost_reported":0.00001}
                })
            }),
        }
    }
}
impl SlowProcessor {
    fn process_job(&self, job: &work::Job, stopping: &AtomicBool) -> Result<work::Completion> {
        assert_eq!(job.stage, work::Stage::Evaluation);
        assert_eq!(job.context, Some(json!({"body":self.expected})));
        self.entered.send(())?;
        while !stopping.load(Ordering::Acquire) {
            if self
                .resume
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_millis(30))
                .is_ok()
            {
                return Ok(work::Completion::NotifyTemplate);
            }
        }
        Err("Interrumpido durante el fixture".into())
    }
}
fn wait_for(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < end, "No se observó el avance esperado");
        std::thread::sleep(Duration::from_millis(15));
    }
}

#[test]
fn monitoring_work_recovers_pending_jobs_and_slow_inference_does_not_delay_the_runner() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let mut document = monitoring_document(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Requiere una respuesta"}),
    );
    document["monitoring"]["options"] = json!(["record", "notify_template"]);
    let receipt = activate_document(&c, &reference, document, &["body"]);
    let id = receipt["id"].as_str().unwrap();
    let messages = || {
        vec![
            record("old", json!({"body":"histórico"})),
            record("first", json!({"body":"primero","private":"no conservar"})),
            record("second", json!({"body":"segundo","private":"no conservar"})),
        ]
    };
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![record("old", json!({"body":"histórico"}))],
    );
    assert_eq!(tick(&c, &clock, id)["output"]["semantic"], 0);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        messages(),
    );
    let event_run = tick(&c, &clock, id)["id"].as_i64().unwrap();
    let reserved = c.0.store.claim_monitoring_work().unwrap().unwrap();
    assert!(
        reserved
            .context
            .as_ref()
            .is_some_and(|value| value.get("private").is_none() && value.get("body").is_some())
    );
    let pending_body = if reserved.context == Some(json!({"body":"primero"})) {
        "segundo"
    } else {
        "primero"
    };
    let fixture = CopyFixture::from(&c, "work");
    let restored = fixture.open();
    let (entered, waiting) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    *fake.processor.lock().unwrap() = Some(Arc::new(SlowProcessor {
        expected: pending_body.into(),
        entered,
        resume: Mutex::new(resume),
    }));
    // Solo el trabajo que quedó pendiente debe entrar en el proveedor.
    let time = clock.clone();
    let mut runner = Runner::start_with_clock(
        restored.clone(),
        fake.clone(),
        ExecutionLock::acquire(&fixture.root.join("runner.lock")).unwrap(),
        Arc::new(move || time.load(Ordering::SeqCst)),
    )
    .unwrap();
    waiting.recv_timeout(Duration::from_secs(5)).unwrap();
    let controller = runner.controller();
    let advancement = policies(&controller, reference.id)["policies"][0]["next_at"].clone();
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        messages(),
    );
    clock.fetch_add(60, Ordering::SeqCst);
    wait_for(|| {
        policies(&controller, reference.id)["policies"][0]["next_at"] != advancement
            && runs(&controller, id)["runs"][0]["code"] == "observation_recorded"
    });
    release.send(()).unwrap();
    wait_for(|| restored.next_template_notice().unwrap().is_some());
    runner.join().unwrap();
    let counts = restored.db.with_connection(|db| Ok(db.query_row(
        "SELECT count(*), sum(state='uncertain'),sum(state='done'),sum(context IS NOT NULL) FROM assignment_monitoring_work",
        [],|r| Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?))
    )?)).unwrap();
    assert_eq!(counts, (2, 1, 1, 0));
    let reopened = fixture.open();
    let notice = reopened.next_template_notice().unwrap().unwrap();
    assert_eq!(notice.template.as_ref().unwrap().kind, "semantic");
    assert!(
        reopened
            .db
            .with_connection(|db| templates::permitted(db, &notice))
            .unwrap()
    );
    reopened.confirm_template(&notice, true).unwrap();
    let details = reopened.execution_run_details(event_run).unwrap();
    let refreshed = details["monitoring_events"].as_array().unwrap();
    let entry = refreshed
        .iter()
        .find(|entry| entry["evaluation_receipt"] == "notify_template")
        .unwrap();
    assert_eq!(entry["decision_activity"]["provider"], "openrouter");
    assert_eq!(entry["decision_activity"]["model"], "typesafe/jev-1.14");
    assert_eq!(entry["decision_activity"]["usage"]["input_tokens"], 42);
    assert_eq!(entry["decision_activity"]["usage"]["output_tokens"], 0);
    assert_eq!(entry["delivery"], "delivered");
    assert!(
        !refreshed
            .iter()
            .find(|entry| entry["evaluation"] == "uncertain")
            .unwrap()
            .as_object()
            .unwrap()
            .contains_key("decision_activity")
    );
}

#[test]
fn four_novelties_reserve_four_evaluations_and_only_escalate_the_fourth() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields
        .lock()
        .unwrap()
        .extend(["body".into(), "thread_excerpt".into()]);
    let mut document = monitoring_document(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Resolver mensajes urgentes"}),
    );
    document["monitoring"]["options"] = json!(["record", "notify_template", "escalate"]);
    let receipt = activate_document(&c, &reference, document, &["body", "thread_excerpt"]);
    let id = receipt["id"].as_str().unwrap();
    let messages = || {
        (1..=4)
            .map(|i| {
                record(
                    &i.to_string(),
                    json!({"body":format!("mensaje {i}"),
        "thread_excerpt":format!("contexto del hilo {i}"),"private":"excluir"}),
                )
            })
            .collect()
    };
    feed(&fake, None, Coverage::Complete, Identity::Stable, vec![]);
    tick(&c, &clock, id);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        messages(),
    );
    let run = tick(&c, &clock, id);
    assert_eq!(run["output"]["semantic"], 4);
    for _ in 0..4 {
        let job = c.0.store.claim_monitoring_work().unwrap().unwrap();
        assert_eq!(job.stage, work::Stage::Evaluation);
        assert!(job.context.as_ref().unwrap().get("private").is_none());
        let choice = if job.context.as_ref().unwrap()["body"] == "mensaje 4" {
            work::Completion::Escalate
        } else {
            work::Completion::Record
        };
        c.0.store
            .finish_monitoring_work(
                &job,
                Some(work::Processing {
                    result: Ok(choice),
                    decision_activity: None,
                }),
            )
            .unwrap();
    }
    let escalation = c.0.store.claim_monitoring_work().unwrap().unwrap();
    assert_eq!(escalation.stage, work::Stage::Delivery);
    assert_eq!(
        escalation.context,
        Some(json!({"body":"mensaje 4","thread_excerpt":"contexto del hilo 4"}))
    );
    assert!(
        c.0.store
            .db
            .with_connection(|db| work::escalation_permitted(
                db,
                escalation.event_id,
                escalation.run_id,
                escalation.policy_revision,
                escalation.destination().unwrap()
            ))
            .unwrap()
    );

    let fixture = CopyFixture::from(&c, "d2-reopen");
    let mut resumed = Controller::view(fixture.open(), fake.clone());
    let time = clock.clone();
    let control = Arc::get_mut(&mut resumed.0).unwrap();
    control.runner_active = true;
    control.clock = Arc::new(move || time.load(Ordering::SeqCst));
    resumed.0.store.recover_monitoring_work().unwrap();
    let pending = resumed.0.store.claim_monitoring_work().unwrap().unwrap();
    assert_eq!(pending.id, escalation.id);
    assert_eq!(pending.context, escalation.context);
    resumed
        .0
        .store
        .finish_monitoring_work(
            &pending,
            Some(work::Processing {
                result: Ok(work::Completion::EscalationQueued),
                decision_activity: None,
            }),
        )
        .unwrap();
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        messages(),
    );
    assert_eq!(tick(&resumed, &clock, id)["output"]["semantic"], 0);
    assert_no_inference_or_delivery(&resumed, &fake);
    let details = resumed
        .0
        .store
        .execution_run_details(pending.run_id)
        .unwrap();
    let events = details["monitoring_events"].as_array().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| event["evaluation_receipt"] == "record")
            .count(),
        3
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event["delivery_receipt"] == "escalation_queued")
            .count(),
        1
    );
    assert!(!details.to_string().contains("contexto del hilo"));
    let authorized = |db: &gennie_db::SqliteConnection| {
        work::escalation_permitted(
            db,
            pending.event_id,
            pending.run_id,
            pending.policy_revision,
            pending.destination().unwrap(),
        )
    };
    assert!(
        resumed
            .0
            .store
            .db
            .with_connection(|db| authorized(db))
            .unwrap()
    );
    let mut current = resumed.0.store.get(reference.id).unwrap();
    current.document.description = "Alcance revisado por el usuario".into();
    resumed
        .0
        .store
        .update(current.id, current.revision, current.document)
        .unwrap();
    assert!(
        !resumed
            .0
            .store
            .db
            .with_connection(|db| authorized(db))
            .unwrap()
    );
}

#[test]
fn delegated_gmail_action_binds_only_the_observed_thread_and_logs_its_receipt() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let mut doc = monitoring_document(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Clasificar el correo"}),
    );
    doc["authorization"]["allowed_routes"] = json!(["http", "web"]);
    doc["monitoring"]["options"] = json!(["record", "notify_template"]);
    doc["monitoring"]["approved_actions"] = json!([{
        "id":"archive","description":"Archivar la conversación","scope":"Solo Recibidos",
        "target":{"kind":"web","plugin_id":"fixture","function":"archive","revision":1},
        "route":"web","arguments":{"id":{"from":"observed_gmail_thread"}},"recipient":null
    }]);
    let receipt = activate_document(&c, &reference, doc, &["body"]);
    let policy = receipt["id"].as_str().unwrap();
    feed(&fake, None, Coverage::Complete, Identity::Stable, vec![]);
    tick(&c, &clock, policy);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![record(
            "abcdef",
            json!({"id":"abcdef","body":"Correo que se clasificó"}),
        )],
    );
    let run = tick(&c, &clock, policy);
    let store = &c.0.store;
    let evaluation = store.claim_monitoring_work().unwrap().unwrap();
    let action = evaluation.action("archive").unwrap();
    let (id, body_hash) = evaluation.observed_gmail_thread(action).unwrap();
    assert_eq!(id, "abcdef");
    assert_eq!(body_hash.len(), 64);
    let body_hash = body_hash.to_owned();
    let mut other_revision = action.clone();
    if let Target::Web { revision, .. } = &mut other_revision.target {
        *revision += 1;
    }
    assert!(evaluation.observed_gmail_thread(&other_revision).is_none());
    store
        .finish_monitoring_work(
            &evaluation,
            Some(work::Processing {
                result: Ok(work::Completion::ActionSelected("archive".into())),
                decision_activity: None,
            }),
        )
        .unwrap();
    let delivery = store.claim_monitoring_work().unwrap().unwrap();
    assert_eq!(
        delivery.observed_gmail_thread(delivery.action("archive").unwrap()),
        Some(("abcdef", body_hash.as_str()))
    );
    assert!(delivery.context.as_ref().unwrap().get("body").is_none());
    store
        .finish_monitoring_work(
            &delivery,
            Some(work::Processing {
                result: Ok(work::Completion::ActionFinished(work::ActionResult {
                    status: work::ActionStatus::Succeeded,
                    web_attempt: Some(5),
                    mcp_attempt: None,
                })),
                decision_activity: None,
            }),
        )
        .unwrap();
    let log = store
        .execution_run_details(run["id"].as_i64().unwrap())
        .unwrap();
    assert!(
        log["monitoring_events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["action_id"] == "archive"
                && event["action_receipt"]["web_attempt_id"] == 5)
    );
    let notice = store.next_template_notice().unwrap().unwrap();
    assert_eq!(notice.template.unwrap().kind, "action");
    assert!(store.claim_monitoring_work().unwrap().is_none());
}

#[test]
fn monitoring_report_uses_recorded_classification_without_executing_the_source() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields
        .lock()
        .unwrap()
        .extend(["body".into(), "referencia".into()]);
    let mut doc = monitoring_document(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Correo que merece revisión"}),
    );
    doc["kind"] = json!("recurring");
    doc["timezone"] = json!("America/Bogota");
    doc["recurrence"] = json!({"frequency":"daily","local_time":"08:00","weekdays":[]});
    doc["notify_at"] = Value::Null;
    doc["monitoring"]["options"] = json!(["record", "daily_report"]);
    let prep = activate_document(&c, &reference, doc, &["body", "referencia"]);
    let saved = c.0.store.get(reference.id).unwrap();
    let mut input = chat_activation(&reference_of(&saved));
    input["arguments"] = json!({"list":"fixture"});
    input["trigger"] = json!("delivery");
    let report = chat_call(
        &chat_tools(&c, Some(1)),
        "assignments_execution_activate",
        input,
    )
    .unwrap();
    let report_id = report["id"].as_str().unwrap();
    let prep_id = prep["id"].as_str().unwrap();
    feed(&fake, None, Coverage::Complete, Identity::Stable, vec![]);
    tick(&c, &clock, prep_id);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![record(
            "abcdef",
            json!({"body":"Cuerpo privado","referencia":"Entrega pendiente"}),
        )],
    );
    tick(&c, &clock, prep_id);
    let job = c.0.store.claim_monitoring_work().unwrap().unwrap();
    c.0.store
        .finish_monitoring_work(
            &job,
            Some(work::Processing {
                result: Ok(work::Completion::DailyReport),
                decision_activity: None,
            }),
        )
        .unwrap();
    let first = report["next_at"].as_str().unwrap();
    let cutoff = schedule::epoch(first).unwrap();
    c.0.store.db.with_connection(|db| {
        db.execute("UPDATE assignment_execution_policies SET created_at='2000-01-01T00:00:00Z' WHERE id=?1",[report_id])?;
        db.execute("UPDATE assignment_execution_policies SET next_at=?2 WHERE id=?1",gennie_db::params![prep_id,schedule::utc(cutoff+172800)?])?;
        db.execute("UPDATE assignment_monitoring_work SET finished_at=?1",[schedule::utc(cutoff-30)?])?;
        db.execute("UPDATE assignment_execution_runs SET state='uncertain' WHERE policy_id=?1 AND id=(SELECT min(id) FROM assignment_execution_runs WHERE policy_id=?1)", [prep_id])?;
        Ok(())
    }).unwrap();
    let previous_effects = fake.effects.load(Ordering::SeqCst);
    clock.store(cutoff, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert!(c.flush_notice().unwrap());
    clock.store(cutoff + 86400, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert!(c.flush_notice().unwrap());
    let notices = fake.accepted.lock().unwrap();
    assert_eq!(notices.len(), 2);
    let first: Value = serde_json::from_str(notices[0].observation.as_deref().unwrap()).unwrap();
    let second: Value = serde_json::from_str(notices[1].observation.as_deref().unwrap()).unwrap();
    assert_eq!(
        first["mensajes_destacados"][0]["referencia"],
        "Entrega pendiente"
    );
    assert!(!first.to_string().contains("Cuerpo privado"));
    assert_eq!(second["desde"], first["hasta"]);
    assert_eq!(second["mensajes_destacados"], json!([]));
    assert_eq!(fake.effects.load(Ordering::SeqCst), previous_effects);
}

#[test]
fn delegated_actions_keep_the_human_parameters_and_recover_without_repeating_a_reserved_effect() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let condition = json!({"kind":"important_message","body_field":"body","criteria":"Revisar el caso pactado"});
    let mut doc = monitoring_document(&c, &reference, condition);
    doc["monitoring"]["options"] = json!(["record", "propose_action"]);
    doc["monitoring"]["share_with_guide"] = json!(["body"]);
    doc["monitoring"]["guide_provider"] = json!("jev");
    doc["monitoring"]["approved_actions"] = json!([{
        "id":"mark","description":"Marcar el registro de prueba","scope":"Registro propio del ensayo",
        "target":{"kind":"web","plugin_id":"fixture","function":"mark","revision":3},"route":"http",
        "arguments":{"recipient":"qa","state":"reviewed"},"recipient":{"argument":"recipient","value":"qa"}
    }]);
    let store = &c.0.store;
    let origin = crate::proposals::Origin {
        conversation_id: 1,
        epoch: 1,
    };
    let error = store
        .update_guarded(
            reference.id,
            reference.revision,
            serde_json::from_value(doc.clone()).unwrap(),
            Some(&origin),
        )
        .unwrap_err();
    assert!(error.to_string().contains("propuesta aprobada"));
    let mut wrong_recipient = doc.clone();
    wrong_recipient["monitoring"]["approved_actions"][0]["arguments"]["recipient"] = json!("other");
    let error = store
        .update(
            reference.id,
            reference.revision,
            serde_json::from_value(wrong_recipient).unwrap(),
        )
        .unwrap_err();
    assert!(error.to_string().contains("destinatario"));
    let receipt = activate_document(&c, &reference, doc, &["body"]);
    let policy = receipt["id"].as_str().unwrap();
    feed(&fake, None, Coverage::Complete, Identity::Stable, vec![]);
    tick(&c, &clock, policy);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![
            record("proposal", json!({"body":"Ampliación"})),
            record("unsupported", json!({"body":"Fuera de alcance"})),
            record("effect", json!({"body":"Actúa según lo acordado"})),
        ],
    );
    let run = tick(&c, &clock, policy);
    for _ in 0..3 {
        let job = store.claim_monitoring_work().unwrap().unwrap();
        assert_eq!(job.stage, work::Stage::Evaluation);
        let result = match job.context.as_ref().unwrap()["body"].as_str().unwrap() {
            "Ampliación" => work::Completion::ActionReview,
            "Fuera de alcance" => work::Completion::ActionSelected("another".into()),
            _ => work::Completion::ActionSelected("mark".into()),
        };
        store
            .finish_monitoring_work(
                &job,
                Some(work::Processing {
                    result: Ok(result),
                    decision_activity: None,
                }),
            )
            .unwrap();
    }
    let effect = store.claim_monitoring_work().unwrap().unwrap();
    assert_eq!(effect.stage, work::Stage::Delivery);
    assert!(effect.context.is_none());
    let action = effect.action(effect.action_id.as_deref().unwrap()).unwrap();
    assert_eq!(
        action.arguments,
        json!({"recipient":"qa","state":"reviewed"})
    );
    store
        .db
        .with_connection(|db| {
            assert!(work::action_permitted(db, &effect, action)?);
            let mut altered = action.clone();
            altered.arguments["state"] = json!("not agreed");
            assert!(!work::action_permitted(db, &effect, &altered)?);
            Ok(())
        })
        .unwrap();
    assert!(store.claim_monitoring_work().unwrap().is_none());
    let copy = CopyFixture::from(&c, "f2-interrupted-action");
    let edited = copy.open();
    let mut revised = edited.get(reference.id).unwrap();
    revised.document.description = "Revisión posterior del alcance".into();
    edited
        .update(reference.id, revised.revision, revised.document)
        .unwrap();
    assert!(
        edited
            .db
            .with_connection(|db| work::action_permitted(db, &effect, action))
            .is_ok_and(|allowed| !allowed)
    );
    drop(edited);
    let before_effect = fake.effects.load(Ordering::SeqCst);
    fake.uncertain.store(true, Ordering::SeqCst);
    assert!(fake.execute(&action.target, &action.arguments).is_err());
    assert_eq!(fake.effects.load(Ordering::SeqCst), before_effect + 1);
    let recovered = copy.open();
    recovered.recover_monitoring_work().unwrap();
    let interrupted = recovered.execution_run_details(effect.run_id).unwrap();
    let events = interrupted["monitoring_events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|event| event["delivery_receipt"] == "interrupted_after_reservation")
    );
    assert!(recovered.claim_monitoring_work().unwrap().is_none());
    assert_eq!(fake.effects.load(Ordering::SeqCst), before_effect + 1);
    assert!(
        recovered
            .db
            .with_connection(|db| work::action_permitted(db, &effect, action))
            .is_ok_and(|allowed| !allowed)
    );
    store
        .finish_monitoring_work(
            &effect,
            Some(work::Processing {
                result: Ok(work::Completion::ActionFinished(work::ActionResult {
                    status: work::ActionStatus::Unconfirmed,
                    web_attempt: Some(77),
                    mcp_attempt: None,
                })),
                decision_activity: None,
            }),
        )
        .unwrap();
    let detail = store
        .execution_run_details(run["id"].as_i64().unwrap())
        .unwrap();
    let events = detail["monitoring_events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|event| event["delivery_receipt"] == "action_unconfirmed"
                && event["action_receipt"]["web_attempt_id"] == 77)
    );
    assert!(
        events
            .iter()
            .any(|event| event["evaluation_receipt"] == "unsupported_choice"
                && event["delivery"].is_null())
    );
    let proposal = events
        .iter()
        .find(|event| event["evaluation_receipt"] == "action_scope_proposed")
        .unwrap();
    assert!(proposal["action_receipt"]["proposal_id"].is_i64());
    assert_eq!(
        store
            .get(reference.id)
            .unwrap()
            .document
            .monitoring
            .unwrap()
            .approved_actions,
        vec![action.clone()]
    );
    assert!(store.claim_monitoring_work().unwrap().is_none());
}

#[test]
fn wording_edit_keeps_existing_items_and_notices_out_of_the_next_review() {
    assert_reconfigured_reference(false);
}

#[test]
fn cadence_and_chat_change_keep_existing_items_out_of_the_next_review() {
    assert_reconfigured_reference(true);
}

fn assert_reconfigured_reference(change_cadence_and_chat: bool) {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("title".into());
    let mut document = monitoring_document(&c, &reference, deadline());
    document["monitoring"]["conditions"] = json!([deadline(), {
        "kind":"relevant_item","subject_field":"title","watch_fields":["title"],
        "criteria":"Ofrecer ayuda"}]);
    document["monitoring"]["include_existing"] = json!(true);
    let policy = activate_document(&c, &reference, document, &["title"]);
    let id = policy["id"].as_str().unwrap();
    let old = || {
        record(
            "old",
            json!({"title":"Buscar camping","status":"pending",
        "due_at":"2026-10-28T12:00:00Z"}),
        )
    };
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![old()],
    );
    let first = tick(&c, &clock, id);
    assert_eq!(first["output"]["baseline"], true);
    assert_eq!(first["output"]["semantic"], 1);
    if run_deadlines(&c, &first)[0]["detected_at"].is_null() {
        assert!(c.step().unwrap());
    }
    let previous_deadline = run_deadlines(&c, &first)[0].clone();
    assert!(previous_deadline["detected_at"].is_string());

    let current =
        c.0.store
            .db
            .with_connection(|db| crate::read(db, reference.id))
            .unwrap();
    let mut updated = current.document.clone();
    let crate::monitoring::Condition::RelevantItem { criteria, .. } =
        &mut updated.monitoring.as_mut().unwrap().conditions[1]
    else {
        panic!("Falta la condición de seguimiento");
    };
    *criteria = "Ofrecer ayuda con un tono informal".into();
    let destination = if change_cadence_and_chat {
        updated.preparation.interval_minutes = Some(5);
        updated.preparation.rationale = Some("Consultar cada cinco minutos".into());
        fake.alternate_destination.store(true, Ordering::SeqCst);
        fake.notice_origin(Some(4)).unwrap()
    } else {
        fake.notice_origin(None).unwrap()
    };
    let saved =
        c.0.store
            .update(current.id, current.revision, updated)
            .unwrap();
    let mut cfg = configuration(reference_of(&saved));
    cfg.expected_policy_revision = policy["revision"].as_u64().unwrap() as u32;
    cfg.arguments = json!({"list":"fixture"});
    cfg.delivery = Some(destination.clone());
    c.configure(cfg).unwrap();
    if change_cadence_and_chat {
        clock.fetch_add(240, Ordering::SeqCst);
    }
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![
            old(),
            record(
                "new",
                json!({"title":"Buscar ideas para la cena","status":"pending"}),
            ),
        ],
    );
    let next = tick(&c, &clock, id);
    assert_eq!(next["output"]["baseline"], false);
    assert_eq!(next["output"]["semantic"], 1);
    let deadline = &run_deadlines(&c, &next)[0];
    assert_eq!(deadline["id"], previous_deadline["id"]);
    assert_eq!(deadline["detected_at"], previous_deadline["detected_at"]);
    let job = c.0.store.claim_monitoring_work().unwrap().unwrap();
    assert_eq!(job.destination(), Some(&destination));
    assert_eq!(
        job.context.unwrap()["fields"]["title"],
        "Buscar ideas para la cena"
    );
}

#[test]
fn legacy_budgets_do_not_limit_guidance_or_drafting() {
    use crate::monitoring::inference::{Kind, reserve};
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let condition =
        json!({"kind":"important_message","body_field":"body","criteria":"Revisar lo urgente"});
    let mut doc = monitoring_document(&c, &reference, condition.clone());
    doc["monitoring"]["conditions"] = json!([condition, deadline()]);
    doc["monitoring"]["options"] = json!(["record", "notify_template", "escalate"]);
    doc["monitoring"]["inference_budget"] = json!({"guide_per_day":1,"llm_per_day":0});
    let receipt = activate_document(&c, &reference, doc, &["body"]);
    let id = receipt["id"].as_str().unwrap();
    let read_rows = |messages: &[&str]| {
        let mut rows = vec![deadline_row("task", "2026-10-29T12:02:20Z", "pending")];
        rows.extend(
            messages
                .iter()
                .map(|body| record(body, json!({"body":body}))),
        );
        feed(&fake, None, Coverage::Complete, Identity::Stable, rows);
        tick(&c, &clock, id)
    };
    read_rows(&[]);
    let run = read_rows(&["first", "second"]);
    let run_id = run["id"].as_i64().unwrap();
    assert_eq!(run["monitoring_usage"]["guide"]["pending"], 2);
    let store = &c.0.store;
    for result in [work::Completion::Escalate, work::Completion::Record] {
        let job = store.claim_monitoring_work().unwrap().unwrap();
        assert_eq!(job.stage, work::Stage::Evaluation);
        store
            .db
            .with_connection(|db| {
                assert!(work::evaluation_permitted(db, &job)?);
                assert!(reserve(db, job.event_id, Kind::Guide)?);
                assert!(!reserve(db, job.event_id, Kind::Guide)?);
                Ok(())
            })
            .unwrap();
        store.finish_monitoring_work(&job, Some(work::Processing {
            result: Ok(result),
                    decision_activity: Some(json!({"provider":"open_router","model":"fixture","status":"chosen","usage":{"input_tokens":110,"output_tokens":12}})),
        })).unwrap();
    }
    let delivery = store.claim_monitoring_work().unwrap().unwrap();
    assert_eq!(delivery.stage, work::Stage::Delivery);
    store
        .db
        .with_connection(|db| {
            assert!(work::reserve_llm(db, delivery.event_id)?);
            assert!(!work::reserve_llm(db, delivery.event_id)?);
            crate::monitoring::inference::finish_llm(db, delivery.event_id, true, None, None)
        })
        .unwrap();
    store
        .finish_monitoring_work(
            &delivery,
            Some(work::Processing {
                result: Ok(work::Completion::EscalationQueued),
                decision_activity: None,
            }),
        )
        .unwrap();
    clock.fetch_add(20, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert_eq!(
        store
            .next_template_notice()
            .unwrap()
            .unwrap()
            .template
            .unwrap()
            .kind,
        "deadline"
    );
    let activity = store.execution_run_details(run_id).unwrap();
    assert_eq!(activity["monitoring_usage"]["reads"], 1);
    assert_eq!(
        activity["monitoring_usage"]["guide"],
        json!({
            "calls":2,"decisions":2,"input_tokens":220,"output_tokens":24,"cached_input_tokens":null,
            "omitted":0,"pending":0,"budget_exhausted":0,
        })
    );
    assert_eq!(
        activity["monitoring_usage"]["llm"],
        json!({
            "calls":1,"input_tokens":null,"output_tokens":null,"omitted":0,"pending":0,"budget_exhausted":0,"unconfirmed":0,
        })
    );
    assert_eq!(
        activity["monitoring_events"][1]["evaluation_receipt"],
        "record"
    );
    let origin = crate::proposals::Origin {
        conversation_id: 3,
        epoch: 1,
    };
    let from_chat = store.execution_for_origin(run_id, &origin).unwrap();
    assert_eq!(
        from_chat["execution"]["monitoring_usage"],
        activity["monitoring_usage"]
    );
    let other_epoch = crate::proposals::Origin { epoch: 2, ..origin };
    assert!(store.execution_for_origin(run_id, &other_epoch).is_err());
    let copied = CopyFixture::from(&c, "d4-budget");
    assert_eq!(
        copied.open().execution_run_details(run_id).unwrap()["monitoring_usage"],
        activity["monitoring_usage"]
    );
}

#[test]
fn approved_opportunities_draft_once_even_after_thirty_previous_drafts() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("title".into());
    let mut document = monitoring_document(
        &c,
        &reference,
        json!({
            "kind":"relevant_item","subject_field":"title","watch_fields":["title"],
            "criteria":"Ofrecer un siguiente paso útil"
        }),
    );
    document["monitoring"]["options"] = json!(["record", "escalate"]);
    document["monitoring"]["include_existing"] = json!(true);
    let receipt = activate_document(&c, &reference, document, &["title"]);
    let policy = receipt["id"].as_str().unwrap();
    let store = &c.0.store;
    for day_item in 1..=31 {
        feed(
            &fake,
            None,
            Coverage::Complete,
            Identity::Stable,
            (1..=day_item)
                .map(|index| {
                    record(
                        &index.to_string(),
                        json!({"title":format!("Buscar opciones {index}")}),
                    )
                })
                .collect(),
        );
        tick(&c, &clock, policy);
        let evaluation = store.claim_monitoring_work().unwrap().unwrap();
        assert_eq!(evaluation.stage, work::Stage::Evaluation);
        store
            .db
            .with_connection(|db| {
                assert!(work::reserve_guide(db, &evaluation, "fixture", "fixture")?);
                assert!(!work::reserve_guide(db, &evaluation, "fixture", "fixture")?);
                Ok(())
            })
            .unwrap();
        store
            .finish_monitoring_work(
                &evaluation,
                Some(work::Processing {
                    result: Ok(work::Completion::Escalate),
                    decision_activity: None,
                }),
            )
            .unwrap();
        let delivery = store.claim_monitoring_work().unwrap().unwrap();
        assert_eq!(delivery.stage, work::Stage::Delivery);
        store
            .db
            .with_connection(|db| {
                assert!(
                    work::reserve_llm(db, delivery.event_id)?,
                    "intervención {day_item}"
                );
                assert!(!work::reserve_llm(db, delivery.event_id)?);
                crate::monitoring::inference::finish_llm(db, delivery.event_id, true, None, None)
            })
            .unwrap();
        store
            .finish_monitoring_work(
                &delivery,
                Some(work::Processing {
                    result: Ok(work::Completion::EscalationQueued),
                    decision_activity: None,
                }),
            )
            .unwrap();
    }
}

#[test]
fn guide_revocation_invalidates_remote_work_and_preserves_the_local_deadline_and_schedule() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let condition =
        json!({"kind":"important_message","body_field":"body","criteria":"Revisar lo urgente"});
    let mut doc = monitoring_document(&c, &reference, condition.clone());
    doc["monitoring"]["conditions"] = json!([condition, deadline()]);
    doc["monitoring"]["options"] = json!(["record", "notify_template", "escalate"]);
    doc["monitoring"]["guide_provider"] = json!("openai_decisions");
    let receipt = activate_document(&c, &reference, doc, &["body"]);
    let id = receipt["id"].as_str().unwrap();
    assert_eq!(receipt["guide_provider"], "openai_decisions");
    let rows = |messages: &[&str]| {
        let mut rows = vec![deadline_row("task", "2026-10-29T12:02:20Z", "pending")];
        rows.extend(
            messages
                .iter()
                .map(|label| record(label, json!({"body":label}))),
        );
        feed(&fake, None, Coverage::Complete, Identity::Stable, rows);
    };
    rows(&[]);
    tick(&c, &clock, id);
    rows(&["notice", "escalate", "in_flight"]);
    let run = tick(&c, &clock, id);
    let mut in_flight = None;
    for _ in 0..3 {
        let job = c.0.store.claim_monitoring_work().unwrap().unwrap();
        let choice = match job.context.as_ref().unwrap()["body"].as_str().unwrap() {
            "notice" => work::Completion::NotifyTemplate,
            "escalate" => work::Completion::Escalate,
            _ => {
                in_flight = Some(job);
                continue;
            }
        };
        c.0.store
            .finish_monitoring_work(
                &job,
                Some(work::Processing {
                    result: Ok(choice),
                    decision_activity: None,
                }),
            )
            .unwrap();
    }
    let in_flight = in_flight.unwrap();
    let pending = c.0.store.next_template_notice().unwrap().unwrap();
    let delivery = c.0.store.claim_monitoring_work().unwrap().unwrap();
    let escalation_allowed = |db: &gennie_db::SqliteConnection| {
        work::escalation_permitted(
            db,
            delivery.event_id,
            delivery.run_id,
            delivery.policy_revision,
            delivery.destination().unwrap(),
        )
    };
    c.0.store
        .db
        .with_connection(|db| {
            assert!(work::evaluation_permitted(db, &in_flight)?);
            assert!(escalation_allowed(db)?);
            assert!(templates::permitted(db, &pending)?);
            Ok(())
        })
        .unwrap();

    let revoked = c
        .request(
            json!({"action":"revoke_guide","policy_id":id,"expected_revision":receipt["revision"]}),
        )
        .unwrap();
    assert_eq!(revoked["state"], "active");
    assert_eq!(revoked["next_at"], "2026-10-29T12:03:00Z");
    assert_eq!(
        revoked["configuration"]["delivery"],
        receipt["configuration"]["delivery"]
    );
    assert!(revoked["guide_provider"].is_null());
    let document = c.0.store.get(reference.id).unwrap().document;
    let plan = document.monitoring.unwrap();
    assert!(!plan.guide_authorized());
    assert!(plan.share_with_guide.is_empty());
    c.0.store
        .db
        .with_connection(|db| {
            assert!(!work::evaluation_permitted(db, &in_flight)?);
            assert!(!escalation_allowed(db)?);
            assert!(!templates::permitted(db, &pending)?);
            assert_eq!(
                db.query_row(
                    "SELECT count(*) FROM assignment_monitoring_work WHERE context IS NOT NULL",
                    [],
                    |r| r.get::<_, i64>(0)
                )?,
                0
            );
            Ok(())
        })
        .unwrap();
    c.0.store.confirm_template(&pending, false).unwrap();
    c.0.store
        .finish_monitoring_work(
            &delivery,
            Some(work::Processing {
                result: Ok(work::Completion::PermissionWithdrawn),
                decision_activity: None,
            }),
        )
        .unwrap();
    c.0.store
        .finish_monitoring_work(
            &in_flight,
            Some(work::Processing {
                result: Ok(work::Completion::NotifyTemplate),
                decision_activity: None,
            }),
        )
        .unwrap();
    let activity =
        c.0.store
            .execution_run_details(run["id"].as_i64().unwrap())
            .unwrap();
    let event = activity["monitoring_events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|event| event["id"] == in_flight.event_id)
        .unwrap();
    assert_eq!(event["evaluation_receipt"], "policy_changed");

    clock.fetch_add(20, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let local = c.0.store.next_template_notice().unwrap().unwrap();
    assert_eq!(local.template.as_ref().unwrap().kind, "deadline");
    assert!(
        c.0.store
            .db
            .with_connection(|db| templates::permitted(db, &local))
            .unwrap()
    );
    c.0.store.confirm_template(&local, true).unwrap();
    rows(&["notice", "escalate", "in_flight", "new"]);
    clock.fetch_add(40, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let latest = runs(&c, id)["runs"][0]["id"].as_i64().unwrap();
    let details = c.0.store.execution_run_details(latest).unwrap();
    assert_eq!(details["output"]["semantic"], 1);
    assert_eq!(
        details["monitoring_events"][0]["evaluation"],
        "without_guide"
    );
    assert_no_inference_or_delivery(&c, &fake);
}

#[test]
fn a_deleted_destination_cancels_the_model_job_but_keeps_reading() {
    struct NoNetwork;
    impl work::Processor for NoNetwork {
        fn process(&self, _: &work::Job, _: &AtomicBool) -> work::Processing {
            panic!("No debe consultarse el Guía para un chat eliminado");
        }
    }
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let mut doc = monitoring_document(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Revisar lo urgente"}),
    );
    doc["monitoring"]["options"] = json!(["record", "notify_template"]);
    doc["monitoring"]["guide_provider"] = json!("jev");
    let receipt = activate_document(&c, &reference, doc, &["body"]);
    let id = receipt["id"].as_str().unwrap();
    feed(&fake, None, Coverage::Complete, Identity::Stable, vec![]);
    tick(&c, &clock, id);
    fake.destination_lost.store(true, Ordering::SeqCst);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![record("entry", json!({"body":"mensaje ficticio"}))],
    );
    let run = tick(&c, &clock, id);
    assert_eq!(run["code"], "observation_recorded");
    assert!(c.process_monitoring_work(&NoNetwork).unwrap());
    let activity =
        c.0.store
            .execution_run_details(run["id"].as_i64().unwrap())
            .unwrap();
    assert_eq!(
        activity["monitoring_events"][0]["evaluation_receipt"],
        "destination_unavailable"
    );
    assert_eq!(
        policies(&c, reference.id)["policies"][0]["next_at"],
        "2026-10-29T12:03:00Z"
    );
    assert_no_inference_or_delivery(&c, &fake);
}

#[test]
fn monitoring_projects_a_failed_decision_without_scheduling_delivery() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let receipt = activate(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Requiere respuesta"}),
        &["body"],
    );
    let id = receipt["id"].as_str().unwrap();
    feed(&fake, None, Coverage::Complete, Identity::Stable, vec![]);
    tick(&c, &clock, id);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![record(
            "new",
            json!({"body":"texto ficticio reservado","private":"campo ajeno al permiso"}),
        )],
    );
    let details = tick(&c, &clock, id);
    let run = details["id"].as_i64().unwrap();
    let job = c.0.store.claim_monitoring_work().unwrap().unwrap();
    let activity_feed = || c.request(json!({"action":"proactivity_activity"})).unwrap();
    let preparing = activity_feed();
    assert_eq!(preparing["reviews"][0]["id"], run);
    assert_eq!(preparing["reviews"][0]["state"], "succeeded");
    assert_eq!(preparing["guide"][0]["criterion"], "Requiere respuesta");
    assert_eq!(preparing["guide"][0]["state"], "running");
    assert!(preparing["guide"][0]["decision_status"].is_null());
    assert!(!preparing.to_string().contains("texto ficticio reservado"));

    c.0.store
        .db
        .with_connection(|db| {
            let tx = db.transaction()?;
            assert!(work::evaluation_permitted(&tx, &job)?);
            assert!(work::reserve_guide(&tx, &job, "openai", "gpt-6-luna")?);
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    let consulting = activity_feed();
    assert_eq!(consulting["guide"][0]["state"], "running");
    assert_eq!(consulting["guide"][0]["decision_status"], "consulting");
    assert_eq!(consulting["guide"][0]["provider"], "openai");
    assert_eq!(consulting["guide"][0]["model"], "gpt-6-luna");
    assert_eq!(
        consulting["guide"][0]["preview"],
        json!({"body":"texto ficticio reservado"})
    );

    let activity = json!({"provider":"openai","model":"gpt-6-luna","reported_model":null,"status":"quota_exceeded",
        "usage":{"input_tokens":null,"output_tokens":null,"cached_input_tokens":null,"cost_reported":null}});
    c.0.store
        .finish_monitoring_work(
            &job,
            Some(work::Processing {
                result: Ok(work::Completion::NoChoice),
                decision_activity: Some(activity.clone()),
            }),
        )
        .unwrap();
    let finished = activity_feed();
    assert_eq!(finished["guide"][0]["state"], "done");
    assert_eq!(finished["guide"][0]["decision_status"], "quota_exceeded");
    assert!(!finished.to_string().contains("texto ficticio reservado"));
    let restored = CopyFixture::from(&c, "decision-activity");
    let reopened = restored.open();
    let authorized = reopened
        .execution_for_origin(
            run,
            &crate::proposals::Origin {
                conversation_id: 3,
                epoch: 1,
            },
        )
        .unwrap();
    let event = &authorized["execution"]["monitoring_events"][0];
    assert_eq!(event["evaluation"], "done");
    assert_eq!(event["evaluation_receipt"], "no_choice");
    assert_eq!(event["decision_activity"], activity);
    assert!(event["delivery"].is_null());
    assert!(!authorized.to_string().contains("texto ficticio reservado"));
    assert!(reopened.claim_monitoring_work().unwrap().is_none());
}

#[test]
fn monitoring_queue_is_bounded_and_keeps_unqueued_novelties_visible() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("body".into());
    let receipt = activate(
        &c,
        &reference,
        json!({"kind":"important_message","body_field":"body","criteria":"Requiere respuesta"}),
        &["body"],
    );
    let id = receipt["id"].as_str().unwrap();
    feed(&fake, None, Coverage::Complete, Identity::Stable, vec![]);
    tick(&c, &clock, id);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        (0..513)
            .map(|n| {
                record(
                    &n.to_string(),
                    json!({"body":"consulta","private":"no guardar"}),
                )
            })
            .collect(),
    );
    let loaded = tick(&c, &clock, id);
    assert_eq!(loaded["output"]["semantic"], 513);
    assert_eq!(loaded["monitoring_events"][0]["evaluation"], "queue_full");
    c.0.store.db.with_connection(|db| {
        assert_eq!(db.query_row("SELECT count(*) FROM assignment_monitoring_work WHERE context=?1",["{\"body\":\"consulta\"}"],|r|r.get::<_,i64>(0))?,512);
        assert_eq!(db.query_row("SELECT count(*) FROM assignment_monitoring_events WHERE evaluation='queue_full'",[],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }).unwrap();
    feed(&fake, None, Coverage::Window, Identity::Stable, vec![]);
    assert_eq!(tick(&c, &clock, id)["output"]["absent"], 0);
    feed(&fake, None, Coverage::Complete, Identity::Stable, vec![]);
    assert_eq!(tick(&c, &clock, id)["output"]["absent"], 513);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![record("0", json!({"body":"consulta"}))],
    );
    assert_eq!(tick(&c, &clock, id)["output"]["semantic"], 0);
    c.request(json!({"action":"pause","policy_id":id,"expected_revision":receipt["revision"]}))
        .unwrap();
    assert!(c.0.store.claim_monitoring_work().unwrap().is_none());
    c.0.store.db.with_connection(|db| {
        assert_eq!(db.query_row("SELECT count(*) FROM assignment_monitoring_work WHERE state='cancelled' AND context IS NULL",[],|r|r.get::<_,i64>(0))?,512);
        Ok(())
    }).unwrap();
}

fn activate_deadline(c: &Controller, reference: &Reference) -> String {
    let receipt = activate(c, reference, deadline(), &[]);
    receipt["id"].as_str().unwrap().to_owned()
}

fn deadline_row(id: &str, due: &str, status: &str) -> Observation {
    record(id, json!({"due_at":due,"status":status}))
}

fn observed_deadline(c: &Controller, assignment_id: i64) -> Value {
    policies(c, assignment_id)["policies"][0]["next_deadline"].clone()
}

fn run_deadlines(c: &Controller, run: &Value) -> Value {
    c.0.store
        .execution_run_details(run["id"].as_i64().unwrap())
        .unwrap()["monitoring_deadlines"]
        .clone()
}

#[test]
fn all_day_deadline_recovers_after_the_local_day_and_enqueues_one_question() {
    let (c, clock, fake, reference) = setup();
    let mut document = monitoring_document(&c, &reference, deadline());
    document["monitoring"]["options"] = json!(["record", "notify_template"]);
    document["monitoring"]["template_style"] = json!("question");
    let receipt = activate_document(&c, &reference, document, &[]);
    let policy = receipt["id"].as_str().unwrap();
    let reading = || {
        feed(
            &fake,
            None,
            Coverage::Complete,
            Identity::Stable,
            vec![
                record(
                    "today",
                    json!({"due_at":{"date":"2026-10-29"},"status":"pending"}),
                ),
                record(
                    "yesterday",
                    json!({"due_at":{"date":"2026-10-28"},"status":"pending","title":"Llamar al taller"}),
                ),
                record(
                    "done",
                    json!({"due_at":{"date":"2026-10-28"},"status":"done"}),
                ),
            ],
        );
        tick(&c, &clock, policy)
    };
    let first = reading();
    assert!(c.step().unwrap());
    let alert = c.0.store.next_template_notice().unwrap().unwrap();
    let template = alert.template.as_ref().unwrap();
    assert!(template.text.is_empty() && template.asked);
    let draft = template.draft.as_ref().unwrap();
    assert_eq!(draft.subject.as_deref(), Some("Llamar al taller"));
    assert_eq!(draft.date.as_deref(), Some("28/10/2026"));
    assert_eq!(run_deadlines(&c, &first)[0]["due_on"], "2026-10-28");
    assert_eq!(
        observed_deadline(&c, reference.id)["due_at"],
        "2026-10-30T05:00:00Z"
    );
    c.0.store.confirm_template(&alert, true).unwrap();
    reading();
    assert!(!c.step().unwrap());
    assert!(c.0.store.next_template_notice().unwrap().is_none());
}

#[test]
fn relevant_items_reopen_and_offer_new_opportunities_without_rechecking_unchanged_rows() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields
        .lock()
        .unwrap()
        .extend(["title".into(), "notes".into()]);
    let mut document = monitoring_document(
        &c,
        &reference,
        json!({
            "kind":"relevant_item","subject_field":"title","watch_fields":["title","notes","status","due_at"],
            "criteria":"Ofrecer ayuda concreta y preguntar cuando falten datos. Respetar aplazamientos.","unchanged_after_minutes":2,
            "active_when":{"field":"status","value":"pending"}
        }),
    );
    document["monitoring"]["options"] = json!(["record", "escalate"]);
    document["monitoring"]["include_existing"] = json!(true);
    let receipt = activate_document(
        &c,
        &reference,
        document,
        &["title", "notes", "status", "due_at"],
    );
    let id = receipt["id"].as_str().unwrap();
    let task = |status: &str, due: Value| {
        record(
            "stable-1",
            json!({
                "title":"Averiguar requisitos técnicos","notes":"","status":status,"due_at":due,"private":"Sin autorización"
            }),
        )
    };
    let review = |mut rows: Vec<Observation>| {
        rows.push(record(
            "old-completed",
            json!({"title":"Comprar jabón","notes":"","status":"completed","due_at":null}),
        ));
        feed(&fake, None, Coverage::Complete, Identity::Stable, rows);
        tick(&c, &clock, id)["output"]["semantic"].as_u64().unwrap()
    };
    let decision = || {
        let job = c.0.store.claim_monitoring_work().unwrap().unwrap();
        let context = job.context.as_ref().unwrap();
        assert_eq!(context["fields"]["notes"], "");
        assert!(context["fields"].get("private").is_none());
        c.0.store
            .finish_monitoring_work(
                &job,
                Some(work::Processing {
                    result: Ok(work::Completion::Record),
                    decision_activity: None,
                }),
            )
            .unwrap();
        context["trigger"].as_str().unwrap().to_owned()
    };
    let pending = || task("pending", Value::Null);
    assert_eq!(review(vec![pending()]), 1);
    assert_eq!(decision(), "existing");
    assert_eq!(review(vec![pending()]), 0);
    assert_eq!(review(vec![pending()]), 1);
    assert_eq!(decision(), "unchanged");
    assert_eq!(review(vec![pending()]), 0);
    let due = json!({"date":"2026-10-30"});
    assert_eq!(review(vec![task("pending", due.clone())]), 1);
    assert_eq!(decision(), "changed");
    assert_eq!(review(vec![task("completed", due.clone())]), 1);
    assert_eq!(decision(), "changed");
    assert_eq!(review(vec![task("completed", due.clone())]), 0);
    assert_eq!(review(vec![task("completed", due.clone())]), 0);
    assert_eq!(
        review(vec![
            task("pending", due),
            record(
                "stable-2",
                json!({"title":"Buscar un servicio","notes":"","status":"pending","due_at":null})
            )
        ]),
        2
    );
    let mut triggers = [decision(), decision()];
    triggers.sort();
    assert_eq!(triggers, ["appeared", "changed"]);
    assert!(c.0.store.claim_monitoring_work().unwrap().is_none());
}

#[test]
fn a_deadline_covers_only_its_own_opportunity_after_delivery() {
    for delivered in [true, false] {
        let (c, clock, fake, reference) = setup();
        fake.source_fields.lock().unwrap().push("title".into());
        let mut document = monitoring_document(&c, &reference, deadline());
        document["monitoring"]["conditions"] = json!([deadline(), {
            "kind":"relevant_item","subject_field":"title","watch_fields":["title","status"],
            "criteria":"Ofrecer ayuda con tareas pendientes"
        }]);
        document["monitoring"]["options"] = json!(["record", "notify_template", "escalate"]);
        document["monitoring"]["include_existing"] = json!(true);
        document["monitoring"]["template_style"] = json!("question");
        let policy = activate_document(&c, &reference, document, &["title"]);
        feed(
            &fake,
            None,
            Coverage::Complete,
            Identity::Stable,
            vec![
                record(
                    "late",
                    json!({"title":"Comprar para la cena","status":"pending","due_at":"2026-10-28T12:00:00Z"}),
                ),
                record(
                    "same-title",
                    json!({"title":"Comprar para la cena","status":"pending"}),
                ),
                record(
                    "unrelated",
                    json!({"title":"Revisar el calendario","status":"pending"}),
                ),
            ],
        );
        let run = tick(&c, &clock, policy["id"].as_str().unwrap());
        let notice = c.0.store.next_template_notice().unwrap().unwrap();
        let template = notice.template.as_ref().unwrap();
        let draft = template.draft.as_ref().unwrap();
        assert_eq!(draft.subject.as_deref(), Some("Comprar para la cena"));
        assert_eq!(draft.facts.as_ref().unwrap()["offer_help"], true);
        assert_eq!(template.covered_events.len(), 1);
        let covered = template.covered_events[0];

        let finish = |job: &work::Job, result| {
            c.0.store
                .finish_monitoring_work(
                    job,
                    Some(work::Processing {
                        result: Ok(result),
                        decision_activity: None,
                    }),
                )
                .unwrap();
        };
        for _ in 0..3 {
            let job = c.0.store.claim_monitoring_work().unwrap().unwrap();
            assert_eq!(job.stage, work::Stage::Evaluation);
            finish(&job, work::Completion::Escalate);
        }
        let other = c.0.store.claim_monitoring_work().unwrap().unwrap();
        assert_ne!(other.event_id, covered);
        assert_eq!(other.context.as_ref().unwrap()["total"], 2);
        finish(&other, work::Completion::EscalationQueued);
        assert!(c.0.store.claim_monitoring_work().unwrap().is_none());

        c.0.store.confirm_template(&notice, delivered).unwrap();
        if delivered {
            assert!(c.0.store.claim_monitoring_work().unwrap().is_none());
            let details =
                c.0.store
                    .execution_run_details(run["id"].as_i64().unwrap())
                    .unwrap();
            assert!(
                details["monitoring_events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|event| event["id"] == covered
                        && event["delivery_receipt"] == "covered_by_deadline")
            );
        } else {
            let retry = c.0.store.claim_monitoring_work().unwrap().unwrap();
            assert_eq!(retry.event_id, covered);
            assert_eq!(retry.stage, work::Stage::Delivery);
        }
    }
}

#[test]
fn opportunities_from_one_read_share_a_recoverable_delivery_and_keep_their_receipts() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("title".into());
    let mut document = monitoring_document(&c, &reference, deadline());
    document["monitoring"]["conditions"] = json!([deadline(), {
       "kind":"relevant_item","subject_field":"title","watch_fields":["title","status"],
       "criteria":"Ofrecer un siguiente paso cuando haga falta"
    }]);
    document["monitoring"]["options"] = json!(["record", "notify_template", "escalate"]);
    document["monitoring"]["include_existing"] = json!(true);
    let receipt = activate_document(&c, &reference, document, &["title"]);
    let id = receipt["id"].as_str().unwrap();
    let rows = (0..11)
        .map(|index| {
            record(
                &index.to_string(),
                json!({
                    "title":format!("Pendiente {index}"), "status":"pending",
                    "due_at":(index == 0).then_some("2026-10-28T12:00:00Z"),
                }),
            )
        })
        .collect();
    feed(&fake, None, Coverage::Complete, Identity::Stable, rows);
    let run = tick(&c, &clock, id);
    assert!(c.step().unwrap());
    let deadline_notice = c.0.store.next_template_notice().unwrap().unwrap();
    assert_eq!(deadline_notice.template.as_ref().unwrap().kind, "deadline");
    c.0.store.confirm_template(&deadline_notice, true).unwrap();

    for index in 0..11 {
        let item = c.0.store.claim_monitoring_work().unwrap().unwrap();
        assert_eq!(item.stage, work::Stage::Evaluation);
        c.0.store
            .finish_monitoring_work(
                &item,
                Some(work::Processing {
                    result: Ok(if index == 0 {
                        work::Completion::Record
                    } else {
                        work::Completion::Escalate
                    }),
                    decision_activity: None,
                }),
            )
            .unwrap();
    }
    let summary = c.0.store.claim_monitoring_work().unwrap().unwrap();
    assert_eq!(summary.context.as_ref().unwrap()["total"], 10);
    assert_eq!(
        summary.context.as_ref().unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    assert_eq!(
        summary.context.as_ref().unwrap()["other_subjects"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    let fixture = CopyFixture::from(&c, "grouped-opportunities");
    let reopened = fixture.open();
    reopened.recover_monitoring_work().unwrap();
    let retried = reopened.claim_monitoring_work().unwrap().unwrap();
    assert_eq!(retried.event_id, summary.event_id);
    assert_eq!(retried.context, summary.context);
    reopened
        .finish_monitoring_work(
            &retried,
            Some(work::Processing {
                result: Ok(work::Completion::EscalationQueued),
                decision_activity: None,
            }),
        )
        .unwrap();
    assert!(reopened.claim_monitoring_work().unwrap().is_none());
    let details = reopened
        .execution_run_details(run["id"].as_i64().unwrap())
        .unwrap();
    let events = details["monitoring_events"].as_array().unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|item| item["delivery_receipt"] == "escalation_grouped")
            .count(),
        9
    );
    assert_eq!(
        events
            .iter()
            .filter(|item| item["delivery_receipt"] == "escalation_queued")
            .count(),
        1
    );
}

fn assert_no_inference_or_delivery(c: &Controller, fake: &Fake) {
    assert!(c.0.store.claim_monitoring_work().unwrap().is_none());
    assert!(c.0.store.next_execution_notice().unwrap().is_none());
    assert!(c.0.store.next_template_notice().unwrap().is_none());
    assert!(fake.accepted.lock().unwrap().is_empty());
}

#[test]
fn templates_reuse_the_same_fact_after_rereading_and_reopening() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields
        .lock()
        .unwrap()
        .push("description".into());
    let mut document = monitoring_document(
        &c,
        &reference,
        json!({"kind":"empty_field","field":"description"}),
    );
    document["monitoring"]["conditions"] = json!([
        {"kind":"empty_field","field":"description"},
        {"kind":"inactivity","fields":["description"],"after_minutes":1},
        {"kind":"changed","field":"status"}
    ]);
    document["monitoring"]["options"] = json!(["record", "notify_template"]);
    document["monitoring"]["template_style"] = json!("question");
    let receipt = activate_document(&c, &reference, document, &[]);
    let id = receipt["id"].as_str().unwrap();
    let read = |controller, description, status| {
        content_read(
            controller,
            &clock,
            &fake,
            id,
            Coverage::Complete,
            Identity::Stable,
            vec![record(
                "a",
                json!({"description":description,"status":status}),
            )],
        )
    };
    let first = read(&c, "", "pending");
    let pending = c.0.store.next_template_notice().unwrap().unwrap();
    let question = pending.template.as_ref().unwrap();
    assert!(question.asked);
    assert!(question.text.is_empty());
    assert_eq!(
        question.draft.as_ref().unwrap().facts.as_ref().unwrap()["event"],
        "empty_field"
    );
    assert_eq!(first["monitoring_notices"][0]["id"], question.id);
    assert_eq!(first["monitoring_notices"][0]["asked"], false);

    let fixture = CopyFixture::from(&c, "c3-templates");
    let mut resumed = Controller::view(fixture.open(), fake.clone());
    let time = clock.clone();
    let control = Arc::get_mut(&mut resumed.0).unwrap();
    control.runner_active = true;
    control.clock = Arc::new(move || time.load(Ordering::SeqCst));
    resumed.0.store.recover_executions().unwrap();
    let second = read(&resumed, "", "done");
    let additional = second["monitoring_notices"].as_array().unwrap();
    assert_eq!(additional.len(), 2);
    assert_eq!(additional[0]["kind"], "change");
    assert_eq!(additional[1]["kind"], "content");
    assert_ne!(additional[1]["id"], question.id);
    assert_eq!(read(&resumed, "", "done")["monitoring_notices"], json!([]));
    let mut delivered = Vec::new();
    while let Some(notice) = resumed.0.store.next_template_notice().unwrap() {
        assert!(
            resumed
                .0
                .store
                .db
                .with_connection(|db| templates::permitted(db, &notice))
                .unwrap()
        );
        assert!(notice.template.as_ref().unwrap().asked);
        resumed.0.store.confirm_template(&notice, true).unwrap();
        delivered.push(notice.event_key);
    }
    assert_eq!(delivered.len(), 3);
    assert!(delivered.contains(&pending.event_key));
    let first_read = resumed
        .0
        .store
        .execution_run_details(pending.run_id)
        .unwrap();
    assert_eq!(first_read["monitoring_notices"][0]["asked"], true);
    assert_eq!(first_read["monitoring_notices"][0]["state"], "delivered");
    assert!(resumed.0.store.confirm_template(&pending, false).is_err());
    assert_no_inference_or_delivery(&resumed, &fake);
}

#[test]
fn a_newly_observed_overdue_task_only_gets_one_notice_across_reviews() {
    let (c, clock, fake, reference) = setup();
    let mut document = monitoring_document(&c, &reference, deadline());
    let mut day = deadline();
    day["notify_before_minutes"] = json!(1440);
    let mut hour = deadline();
    hour["notify_before_minutes"] = json!(60);
    document["monitoring"]["conditions"] = json!([day, hour, deadline()]);
    document["monitoring"]["options"] = json!(["record", "notify_template"]);
    activate_document(&c, &reference, document, &[]);
    for first in [true, false] {
        clock.fetch_add(60, Ordering::SeqCst);
        feed(
            &fake,
            None,
            Coverage::Complete,
            Identity::Stable,
            vec![
                deadline_row("permit", "2026-10-26T12:00:00Z", "pending"),
                deadline_row("done", "2026-10-26T12:00:00Z", "completed"),
            ],
        );
        assert!(c.step().unwrap());
        if first {
            if c.0.store.next_template_notice().unwrap().is_none() {
                assert!(c.step().unwrap());
            }
            let notice = c.0.store.next_template_notice().unwrap().unwrap();
            assert!(
                !notice
                    .template
                    .as_ref()
                    .unwrap()
                    .draft
                    .as_ref()
                    .unwrap()
                    .advance
            );
            c.0.store.confirm_template(&notice, true).unwrap();
        }
        assert!(!c.step().unwrap());
        assert!(c.0.store.next_template_notice().unwrap().is_none());
    }
}

#[test]
fn a_pending_reminder_warns_before_its_due_time_and_again_only_when_it_expires() {
    let (c, clock, fake, reference) = setup();
    let due = deadline();
    let mut advance = due.clone();
    advance["notify_before_minutes"] = json!(1);
    let mut document = monitoring_document(&c, &reference, due.clone());
    document["monitoring"]["conditions"] = json!([advance, due]);
    document["monitoring"]["options"] = json!(["record", "notify_template"]);
    let policy = activate_document(&c, &reference, document, &[]);
    let policy_id = policy["id"].as_str().unwrap();
    let read = || {
        let mut task = deadline_row("permit", "2026-10-29T12:02:20Z", "pending");
        task.fields
            .insert("title".into(), json!("Renovar el permiso"));
        feed(
            &fake,
            None,
            Coverage::Complete,
            Identity::Stable,
            vec![task],
        );
        assert!(c.step().unwrap());
    };
    clock.fetch_add(60, Ordering::SeqCst);
    read();
    assert!(c.0.store.next_template_notice().unwrap().is_none());
    clock.fetch_add(19, Ordering::SeqCst);
    assert!(!c.step().unwrap());
    clock.fetch_add(1, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let advance = c.0.store.next_template_notice().unwrap().unwrap();
    let facts = advance.template.as_ref().unwrap().draft.as_ref().unwrap();
    assert_eq!(facts.date.as_deref(), Some("29/10/2026 07:02:20"));
    assert_eq!(facts.subject.as_deref(), Some("Renovar el permiso"));
    assert!(facts.advance);
    c.0.store.confirm_template(&advance, true).unwrap();
    assert!(!c.step().unwrap());

    clock.fetch_add(40, Ordering::SeqCst);
    read();
    assert!(!c.step().unwrap());
    clock.fetch_add(20, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let overdue = c.0.store.next_template_notice().unwrap().unwrap();
    let facts = overdue.template.as_ref().unwrap().draft.as_ref().unwrap();
    assert_eq!(facts.date.as_deref(), Some("29/10/2026 07:02:20"));
    assert_eq!(facts.subject.as_deref(), Some("Renovar el permiso"));
    assert!(!facts.advance);
    assert_ne!(overdue.event_key, advance.event_key);
    c.0.store.confirm_template(&overdue, true).unwrap();
    assert!(!c.step().unwrap());
    assert_eq!(runs(&c, policy_id)["runs"].as_array().unwrap().len(), 2);
    assert_no_inference_or_delivery(&c, &fake);
}

#[test]
fn contextual_deadline_uses_only_authorized_fields_and_preserves_its_receipt() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields.lock().unwrap().push("title".into());
    let mut document = monitoring_document(&c, &reference, deadline());
    document["monitoring"]["source"]["name"] = json!("Recordatorios de prueba");
    document["monitoring"]["conditions"] = json!([deadline(), {
        "kind":"relevant_item","subject_field":"title","watch_fields":["title"],"criteria":"Detectar pendientes ficticios"
    }]);
    document["monitoring"]["options"] = json!(["record", "notify_template", "escalate"]);
    document["monitoring"]["template_style"] = json!("question");
    document["monitoring"]["inference_budget"] = json!({"guide_per_day":30,"llm_per_day":1});
    let receipt = activate_document(&c, &reference, document, &["title", "due_at"]);
    let id = receipt["id"].as_str().unwrap();
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![
            record(
                "shared",
                json!({"due_at":"2026-10-29T12:01:20Z","status":"pending","title":"Renovar el permiso"}),
            ),
            record(
                "unshared",
                json!({"due_at":"2026-10-29T12:01:20Z","status":"pending","titulo":"Título privado"}),
            ),
        ],
    );
    tick(&c, &clock, id);
    clock.fetch_add(20, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let handed_off = || {
        let notice = c.0.store.next_template_notice().unwrap().unwrap();
        let draft = notice.template.as_ref().unwrap().draft.as_ref().unwrap();
        assert_eq!(draft.source, "Recordatorios de prueba");
        assert_eq!(draft.date.as_deref(), Some("29/10/2026 07:01:20"));
        assert!(!draft.advance);
        c.0.store
            .db
            .with_connection(|db| {
                assert!(templates::draft_handoff(db, &notice)?);
                assert_eq!(
                    templates::draft_notice(db, &notice.event_key)?,
                    Some(notice.clone())
                );
                Ok(())
            })
            .unwrap();
        notice
    };
    let notices = [handed_off(), handed_off()];
    let mut subjects = notices.each_ref().map(|notice| {
        notice
            .template
            .as_ref()
            .unwrap()
            .draft
            .as_ref()
            .unwrap()
            .subject
            .as_deref()
    });
    subjects.sort();
    assert_eq!(subjects, [None, Some("Renovar el permiso")]);
    assert!(c.0.store.next_template_notice().unwrap().is_none());
    c.0.store
        .db
        .with_connection(|db| {
            assert!(templates::reserve_local_draft(db, &notices[0])?);
            assert!(templates::reserve_local_draft(db, &notices[1])?);
            assert!(!templates::reserve_local_draft(db, &notices[1])?);
            Ok(())
        })
        .unwrap();
    c.request(
        json!({"action":"revoke_guide","policy_id":id,"expected_revision":receipt["revision"]}),
    )
    .unwrap();
    c.0.store
        .db
        .with_connection(|db| {
            for notice in notices {
                assert!(!templates::permitted(db, &notice)?);
                templates::finish_local_draft(db, &notice.event_key, false)?;
                assert!(templates::draft_notice(db, &notice.event_key)?.is_none());
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn templates_discard_resolved_deadlines_and_record_operational_notices_without_inference() {
    let (c, clock, fake, reference) = setup();
    let mut document = monitoring_document(&c, &reference, deadline());
    document["monitoring"]["options"] = json!(["record", "notify_template"]);
    let receipt = activate_document(&c, &reference, document, &[]);
    let id = receipt["id"].as_str().unwrap();
    let feed_task = |status| {
        feed(
            &fake,
            None,
            Coverage::Complete,
            Identity::Stable,
            vec![deadline_row("a", "2026-10-29T12:01:20Z", status)],
        )
    };
    feed_task("pending");
    tick(&c, &clock, id);
    clock.fetch_add(20, Ordering::SeqCst);
    assert!(c.step().unwrap());
    let deadline = c.0.store.next_template_notice().unwrap().unwrap();
    let template = deadline.template.as_ref().unwrap();
    assert_eq!(template.kind, "deadline");
    assert!(!template.asked);
    assert_eq!(
        template.draft.as_ref().unwrap().date.as_deref(),
        Some("29/10/2026 07:01:20")
    );
    let eligible = |notice| {
        c.0.store
            .db
            .with_connection(|db| templates::permitted(db, notice))
            .unwrap()
    };
    assert!(eligible(&deadline));
    feed_task("done");
    clock.fetch_add(40, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert!(!eligible(&deadline));
    c.0.store.confirm_template(&deadline, false).unwrap();

    fake.source_fields.lock().unwrap().clear();
    let failed = tick(&c, &clock, id);
    assert_eq!(failed["code"], "preflight_failed");
    assert_eq!(failed["monitoring_notices"][0]["kind"], "operation");
    assert_eq!(failed["monitoring_notices"][0]["asked"], false);
    let operation = c.0.store.next_template_notice().unwrap().unwrap();
    assert!(eligible(&operation));
    assert_eq!(
        operation
            .template
            .as_ref()
            .unwrap()
            .draft
            .as_ref()
            .unwrap()
            .facts
            .as_ref()
            .unwrap()["paused"],
        true
    );
    c.0.store.confirm_template(&operation, true).unwrap();
    assert_no_inference_or_delivery(&c, &fake);
}

#[test]
fn deadline_local_timer_replaces_a_postponement_and_withdraws_completed_candidates() {
    let (c, clock, fake, reference) = setup();
    let id = activate_deadline(&c, &reference);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![
            deadline_row("move", "2026-10-29T07:02:00", "pending"),
            deadline_row("finish", "2026-10-29T12:02:15Z", "pending"),
            record("undated", json!({"status":"pending"})),
            deadline_row("date_only", "2026-10-29", "pending"),
            deadline_row("already_done", "2026-10-29T07:01:05", "done"),
        ],
    );
    let first = tick(&c, &clock, &id);
    assert_eq!(run_deadlines(&c, &first).as_array().unwrap().len(), 2);
    assert_eq!(
        observed_deadline(&c, reference.id)["due_at"],
        "2026-10-29T12:02:00Z"
    );

    // La lectura tiene prioridad cuando coincide con la fecha anterior.
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![
            deadline_row("move", "2026-10-29T08:02:30-04:00", "pending"),
            deadline_row("finish", "2026-10-29T12:02:15Z", "done"),
            record("undated", json!({"status":"pending"})),
        ],
    );
    let postponed = tick(&c, &clock, &id);
    assert_eq!(
        observed_deadline(&c, reference.id)["due_at"],
        "2026-10-29T12:02:30Z"
    );
    assert!(
        run_deadlines(&c, &first)
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["active"] == false && r["detected_at"].is_null())
    );
    assert_eq!(
        c.0.store
            .next_execution(clock.load(Ordering::SeqCst))
            .unwrap(),
        Some(schedule::epoch("2026-10-29T12:02:30Z").unwrap())
    );

    clock.fetch_add(29, Ordering::SeqCst);
    assert!(!c.step().unwrap());
    clock.fetch_add(1, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert!(!c.step().unwrap());
    assert_eq!(fake.effects.load(Ordering::SeqCst), 2);
    assert_eq!(
        run_deadlines(&c, &postponed)[0]["detected_at"],
        "2026-10-29T12:02:30Z"
    );
    assert!(observed_deadline(&c, reference.id).is_null());

    feed(
        &fake,
        None,
        Coverage::Window,
        Identity::Stable,
        vec![deadline_row("move", "2026-10-29T12:02:30Z", "done")],
    );
    let completed = tick(&c, &clock, &id);
    assert_eq!(completed["code"], "observation_recorded");
    let receipt = run_deadlines(&c, &postponed);
    assert_eq!(receipt[0]["active"], false);
    assert_eq!(receipt[0]["detected_at"], "2026-10-29T12:02:30Z");
    assert_no_inference_or_delivery(&c, &fake);
}

#[test]
fn deadline_reopens_requires_fresh_evidence_and_records_each_occurrence_once() {
    let (c, clock, fake, reference) = setup();
    let id = activate_deadline(&c, &reference);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![
            deadline_row("soon", "2026-10-29T12:01:20Z", "pending"),
            deadline_row("at_next_poll", "2026-10-29T12:02:00Z", "pending"),
        ],
    );
    let first = tick(&c, &clock, &id);
    let fixture = CopyFixture::from(&c, "c1-deadline");
    let mut resumed = Controller::view(fixture.open(), fake.clone());
    let time = clock.clone();
    let control = Arc::get_mut(&mut resumed.0).unwrap();
    control.runner_active = true;
    control.clock = Arc::new(move || time.load(Ordering::SeqCst));
    resumed.0.store.recover_executions().unwrap();

    clock.fetch_add(20, Ordering::SeqCst);
    assert!(resumed.step().unwrap());
    clock.fetch_sub(5, Ordering::SeqCst);
    assert!(!resumed.step().unwrap());
    clock.fetch_add(5, Ordering::SeqCst);
    assert!(!resumed.step().unwrap());
    assert_eq!(
        run_deadlines(&resumed, &first)[0]["detected_at"],
        "2026-10-29T12:01:20Z"
    );
    assert_eq!(fake.effects.load(Ordering::SeqCst), 1);

    // Un solapamiento no renueva la evidencia anterior ni registra un falso vencimiento.
    clock.fetch_add(40, Ordering::SeqCst);
    fake.busy_preparing.store(true, Ordering::SeqCst);
    assert!(resumed.step().unwrap());
    assert!(!resumed.step().unwrap());
    assert!(observed_deadline(&resumed, reference.id).is_null());
    assert!(run_deadlines(&resumed, &first)[1]["detected_at"].is_null());

    fake.busy_preparing.store(false, Ordering::SeqCst);
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![
            deadline_row("soon", "2026-10-29T12:01:20Z", "pending"),
            deadline_row("at_next_poll", "2026-10-29T12:02:00Z", "pending"),
        ],
    );
    let refreshed = tick(&resumed, &clock, &id);
    assert!(resumed.step().unwrap());
    assert!(!resumed.step().unwrap());
    let recorded = run_deadlines(&resumed, &refreshed);
    assert_eq!(recorded[0]["detected_at"], "2026-10-29T12:01:20Z");
    assert_eq!(recorded[1]["detected_at"], "2026-10-29T12:03:00Z");
    assert_eq!(fake.effects.load(Ordering::SeqCst), 2);
    assert_no_inference_or_delivery(&resumed, &fake);
}

#[test]
fn deadline_respects_until_after_the_last_source_review() {
    let (c, clock, fake, reference) = setup();
    let doc = monitoring_document(&c, &reference, deadline());
    let record =
        c.0.store
            .update(
                reference.id,
                reference.revision,
                serde_json::from_value(doc).unwrap(),
            )
            .unwrap();
    let mut cfg = configuration(reference_of(&record));
    cfg.arguments = json!({"list":"fixture"});
    cfg.delivery = Some(fake.notice_origin(None).unwrap());
    cfg.until = Some("2026-10-29T12:01:40Z".into());
    let policy = c.configure(cfg).unwrap();
    let id = policy["id"].as_str().unwrap();
    feed(
        &fake,
        None,
        Coverage::Complete,
        Identity::Stable,
        vec![
            deadline_row("inside", "2026-10-29T12:01:25Z", "pending"),
            deadline_row("outside", "2026-10-29T12:01:41Z", "pending"),
        ],
    );
    let last = tick(&c, &clock, id);
    assert_eq!(
        policies(&c, reference.id)["policies"][0]["state"],
        "completed"
    );
    assert_eq!(run_deadlines(&c, &last).as_array().unwrap().len(), 1);
    assert_eq!(
        c.0.store
            .next_execution(clock.load(Ordering::SeqCst))
            .unwrap(),
        Some(schedule::epoch("2026-10-29T12:01:25Z").unwrap())
    );
    clock.fetch_add(25, Ordering::SeqCst);
    assert!(c.step().unwrap());
    assert!(!c.step().unwrap());
    assert_eq!(
        run_deadlines(&c, &last)[0]["detected_at"],
        "2026-10-29T12:01:25Z"
    );
    assert_eq!(fake.effects.load(Ordering::SeqCst), 1);
    assert_no_inference_or_delivery(&c, &fake);
}

fn content_read(
    c: &Controller,
    clock: &AtomicI64,
    fake: &Fake,
    id: &str,
    coverage: Coverage,
    identity: Identity,
    rows: Vec<Observation>,
) -> Value {
    feed(fake, None, coverage, identity, rows);
    tick(c, clock, id)
}

#[test]
fn content_rules_only_record_confirmed_blank_text_once_per_episode() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields
        .lock()
        .unwrap()
        .push("description".into());
    let receipt = activate(
        &c,
        &reference,
        json!({"kind":"empty_field","field":"description"}),
        &[],
    );
    let id = receipt["id"].as_str().unwrap();
    let read = |rows| {
        content_read(
            &c,
            &clock,
            &fake,
            id,
            Coverage::Complete,
            Identity::Stable,
            rows,
        )
    };
    let first = read(vec![
        record("empty", json!({"description":""})),
        record("space", json!({"description":" \t\u{00a0}"})),
        record("missing", json!({})),
        record("null", json!({"description":null})),
        record("boolean", json!({"description":false})),
        record("text", json!({"description":"contenido de la fuente"})),
    ]);
    let facts = first["monitoring_local_facts"].as_array().unwrap();
    assert_eq!(facts.len(), 2);
    assert!(
        facts
            .iter()
            .all(|fact| fact["message"] == "Campo de texto vacío"
                && fact["fields"] == json!(["description"])
                && fact["unchanged_since"].is_null())
    );

    let same = read(vec![
        record("empty", json!({"description":"\t"})),
        record("space", json!({"description":null})),
    ]);
    assert_eq!(same["monitoring_local_facts"].as_array().unwrap().len(), 1);
    let repeated = &same["monitoring_local_facts"][0];
    assert_eq!(repeated["recorded_run_id"], first["id"]);
    assert!(
        facts
            .iter()
            .any(|previous| previous["id"] == repeated["id"])
    );
    assert_eq!(
        read(vec![record("empty", json!({"description":"Ahora sí"}))])["monitoring_local_facts"],
        json!([])
    );
    let again = read(vec![record("empty", json!({"description":""}))]);
    assert_ne!(again["monitoring_local_facts"][0]["id"], repeated["id"]);
    assert_eq!(
        again["monitoring_local_facts"][0]["recorded_run_id"],
        again["id"]
    );
    assert_no_inference_or_delivery(&c, &fake);
}

#[test]
fn content_rules_preserve_inactivity_across_reopen_and_compare_only_watched_fields() {
    let (c, clock, fake, reference) = setup();
    fake.source_fields
        .lock()
        .unwrap()
        .extend(["title".into(), "description".into()]);
    let receipt = activate_conditions(
        &c,
        &reference,
        vec![
            json!({"kind":"inactivity","fields":["title","description"],"after_minutes":2}),
            json!({"kind":"changed","field":"status"}),
        ],
        &[],
    );
    let id = receipt["id"].as_str().unwrap();
    let read = |controller, title, description, status| {
        content_read(
            controller,
            &clock,
            &fake,
            id,
            Coverage::Window,
            Identity::Stable,
            vec![record(
                "task",
                json!({"title":title,"description":description,"status":status}),
            )],
        )
    };
    assert_eq!(
        read(&c, "Título", "Texto privado de prueba", "pending")["monitoring_local_facts"],
        json!([])
    );
    let unrelated = read(&c, "Título", "Texto privado de prueba", "done");
    assert_eq!(unrelated["output"]["changed"], 1);
    assert_eq!(unrelated["monitoring_local_facts"], json!([]));

    let fixture = CopyFixture::from(&c, "c2-local");
    let mut resumed = Controller::view(fixture.open(), fake.clone());
    let time = clock.clone();
    let control = Arc::get_mut(&mut resumed.0).unwrap();
    control.runner_active = true;
    control.clock = Arc::new(move || time.load(Ordering::SeqCst));
    resumed.0.store.recover_executions().unwrap();
    let qualifies = read(&resumed, "Título", "Texto privado de prueba", "pending");
    let fact = &qualifies["monitoring_local_facts"][0];
    assert_eq!(fact["unchanged_since"], "2026-10-29T12:01:00Z");
    assert_eq!(
        fact["message"],
        "Sin cambios observados desde 2026-10-29T12:01:00Z"
    );
    assert_eq!(fact["fields"], json!(["title", "description"]));
    assert!(!fact.to_string().contains("Texto privado"));
    let visible = resumed
        .0
        .store
        .execution_for_origin(
            qualifies["id"].as_i64().unwrap(),
            &crate::proposals::Origin {
                conversation_id: 3,
                epoch: 1,
            },
        )
        .unwrap();
    assert_eq!(visible["execution"]["monitoring_local_facts"][0], *fact);
    let intermediate = read(&resumed, "Título", "Texto privado de prueba", "pending");
    let latest = read(&resumed, "Título", "Texto privado de prueba", "pending");
    assert_eq!(latest["monitoring_local_facts"][0]["id"], fact["id"]);
    assert_eq!(
        resumed
            .0
            .store
            .execution_run_details(intermediate["id"].as_i64().unwrap())
            .unwrap()["monitoring_local_facts"][0],
        *fact
    );

    assert_eq!(
        read(&resumed, "Título", "Otro texto", "pending")["monitoring_local_facts"],
        json!([])
    );
    assert_eq!(
        read(&resumed, "Título", "Otro texto", "pending")["monitoring_local_facts"],
        json!([])
    );
    let new = read(&resumed, "Título", "Otro texto", "pending");
    assert_ne!(new["monitoring_local_facts"][0]["id"], fact["id"]);
    assert_eq!(
        new["monitoring_local_facts"][0]["unchanged_since"],
        "2026-10-29T12:06:00Z"
    );
    assert_no_inference_or_delivery(&resumed, &fake);
}

#[test]
fn content_rules_do_not_continue_inactivity_across_uncomparable_observations() {
    let (c, clock, fake, reference) = setup();
    let receipt = activate(
        &c,
        &reference,
        json!({"kind":"inactivity","fields":["status"]}),
        &[],
    );
    let id = receipt["id"].as_str().unwrap();
    let task = || record("a", json!({"status":"pending"}));
    let read = |coverage, identity, rows| {
        content_read(&c, &clock, &fake, id, coverage, identity, rows)["monitoring_local_facts"]
            .clone()
    };
    for (coverage, identity, rows) in [
        (Coverage::Window, Identity::Stable, vec![task()]),
        (Coverage::Window, Identity::Stable, vec![]),
        (Coverage::Window, Identity::Stable, vec![task()]),
        (Coverage::Complete, Identity::Stable, vec![task()]),
        (Coverage::Complete, Identity::Approximate, vec![task()]),
        (Coverage::Complete, Identity::Stable, vec![task()]),
        (Coverage::Incomplete, Identity::Stable, vec![task()]),
        (Coverage::Complete, Identity::Stable, vec![task()]),
        (
            Coverage::Complete,
            Identity::Stable,
            vec![record("a", json!({}))],
        ),
        (Coverage::Complete, Identity::Stable, vec![task(), task()]),
        (Coverage::Complete, Identity::Stable, vec![task()]),
    ] {
        assert_eq!(read(coverage, identity, rows), json!([]));
    }
    let certain = read(Coverage::Complete, Identity::Stable, vec![task()]);
    assert_eq!(certain[0]["unchanged_since"], "2026-10-29T12:11:00Z");
    fake.busy_preparing.store(true, Ordering::SeqCst);
    assert_eq!(tick(&c, &clock, id)["code"], "target_busy");
    fake.busy_preparing.store(false, Ordering::SeqCst);
    assert_eq!(
        read(Coverage::Complete, Identity::Stable, vec![task()]),
        json!([])
    );
    assert_eq!(
        read(Coverage::Complete, Identity::Stable, vec![task()])[0]["unchanged_since"],
        "2026-10-29T12:14:00Z"
    );
    assert_no_inference_or_delivery(&c, &fake);
}

#[test]
fn content_rules_compare_completed_paginated_snapshots() {
    let (c, clock, fake, reference) = setup();
    let receipt = activate(
        &c,
        &reference,
        json!({"kind":"inactivity","fields":["status"]}),
        &[],
    );
    let id = receipt["id"].as_str().unwrap();
    let task = || record("a", json!({"status":"pending"}));
    for poll in 0..2 {
        feed(
            &fake,
            None,
            Coverage::Page {
                next: Some("next".into()),
            },
            Identity::Stable,
            vec![task()],
        );
        assert_eq!(tick(&c, &clock, id)["monitoring_local_facts"], json!([]));
        feed(
            &fake,
            Some("next"),
            Coverage::Page { next: None },
            Identity::Stable,
            vec![],
        );
        let final_page = tick(&c, &clock, id);
        if poll == 0 {
            assert_eq!(final_page["monitoring_local_facts"], json!([]));
        } else {
            assert_eq!(
                final_page["monitoring_local_facts"][0]["unchanged_since"],
                "2026-10-29T12:01:00Z"
            );
        }
    }
    assert_no_inference_or_delivery(&c, &fake);
}

#[test]
fn content_rules_schema_and_store_require_distinct_watched_fields_and_valid_duration() {
    let (c, _, _, reference) = setup();
    let base = monitoring_document(
        &c,
        &reference,
        json!({"kind":"inactivity","fields":["status"],"after_minutes":2}),
    );
    let schema = crate::tools::document_schema();
    let validate = jsonschema::validator_for(&schema).unwrap();
    assert!(validate.is_valid(&base));
    for condition in [
        json!({"kind":"inactivity","fields":[]}),
        json!({"kind":"inactivity","fields":["status","status"]}),
        json!({"kind":"inactivity","fields":["status"],"after_minutes":0}),
    ] {
        let mut proposed = base.clone();
        proposed["monitoring"]["conditions"] = json!([condition]);
        assert!(!validate.is_valid(&proposed));
        assert!(
            c.0.store
                .update(
                    reference.id,
                    reference.revision,
                    serde_json::from_value(proposed).unwrap()
                )
                .is_err()
        );
    }
    assert_eq!(
        c.0.store.get(reference.id).unwrap().revision,
        reference.revision
    );
}

#[test]
fn continuous_tasks_group_pending_then_only_report_real_changes() {
    let (c, clock, fake, reference) = setup();
    let mut advance = deadline();
    advance["notify_before_minutes"] = json!(60);
    let mut doc = monitoring_document(&c, &reference, advance);
    doc["monitoring"]["task_updates"] = json!(true);
    doc["monitoring"]["options"] = json!(["record", "notify_template"]);
    let policy = activate_document(&c, &reference, doc, &[]);
    let saved = c.0.store.get(reference.id).unwrap();
    assert_eq!(saved.document.monitoring.unwrap().conditions.len(), 2);
    for pass in 0..3 {
        let mut rows = vec![
            record(
                "a",
                json!({"title":"Llamar al taller","status":"pending","due_at":null}),
            ),
            record("b", json!({"title":"No incluir","status":"completed"})),
            deadline_row(
                "c",
                if pass == 2 {
                    "2027-02-01T10:00:00Z"
                } else {
                    "2027-01-01T10:00:00Z"
                },
                "pending",
            ),
        ];
        if pass == 2 {
            rows.push(record(
                "d",
                json!({"title":"Revisar el presupuesto","status":"pending"}),
            ));
        }
        feed(&fake, None, Coverage::Complete, Identity::Stable, rows);
        tick(&c, &clock, policy["id"].as_str().unwrap());
        if pass != 1 {
            let notice = c.0.store.next_template_notice().unwrap().unwrap();
            notice.validate().unwrap();
            let draft = notice.template.as_ref().unwrap().draft.as_ref().unwrap();
            let facts = draft.facts.as_ref().unwrap();
            assert_eq!(facts["pending"], if pass == 0 { 2 } else { 3 });
            assert_eq!(facts["without_visible_date"], if pass == 0 { 1 } else { 2 });
            assert!(!facts.to_string().contains("No incluir"));
            if pass == 2 {
                assert_eq!(facts["new_pending"], 1);
                assert_eq!(facts["rescheduled"], 1);
            }
            c.0.store.confirm_template(&notice, true).unwrap();
        }
        assert!(c.0.store.next_template_notice().unwrap().is_none());
    }
}

#[test]
fn creation_requires_a_choice_between_continuous_tracking_and_specific_alerts() {
    let (c, _, _, reference) = setup();
    let tools = crate::tools(c.0.store.clone());
    let mut hour = deadline();
    hour["notify_before_minutes"] = json!(60);
    let mut doc = monitoring_document(&c, &reference, hour);
    doc["monitoring"]["options"] = json!(["record", "notify_template"]);
    doc["follow_up"] = json!({"scope":"Tareas","decision_guidance":"Priorizar los plazos"});
    let create = |key: &str, doc: &Value| {
        chat_call(
            &tools,
            "assignments_create",
            json!({"request_key":key,"document":doc}),
        )
    };
    assert!(
        create("tasks", &doc)
            .unwrap_err()
            .to_string()
            .contains("task_updates")
    );
    doc["monitoring"]["task_updates"] = json!(true);
    let saved = create("tasks", &doc).unwrap();
    assert_eq!(
        saved["assignment"]["document"]["monitoring"]["conditions"][1],
        deadline()
    );
    assert_eq!(saved["execution_enabled"], false);
    doc["monitoring"]["task_updates"] = json!(false);
    assert_eq!(
        create("alarm", &doc).unwrap()["assignment"]["document"]["monitoring"]["conditions"],
        doc["monitoring"]["conditions"]
    );
}

#[test]
fn task_summary_ranks_overdue_before_future_and_undated_items() {
    let (c, clock, fake, reference) = setup();
    let mut doc = monitoring_document(&c, &reference, deadline());
    doc["monitoring"]["task_updates"] = json!(true);
    doc["monitoring"]["options"] = json!(["record", "notify_template"]);
    let policy = activate_document(&c, &reference, doc, &[]);
    let rows = [
        "2027-06-01T12:00:00Z",
        "2026-09-10T12:00:00Z",
        "2027-04-01T12:00:00Z",
        "2027-02-01T12:00:00Z",
        "",
    ]
    .iter()
    .enumerate()
    .map(|(i, due)| {
        record(
            &format!("task{i}"),
            json!({"status":"pending","title":format!("Tarea {i}"),"due_at":due}),
        )
    })
    .collect();
    feed(&fake, None, Coverage::Complete, Identity::Stable, rows);
    tick(&c, &clock, policy["id"].as_str().unwrap());
    let notice = c.0.store.next_template_notice().unwrap().unwrap();
    let facts = notice.template.unwrap().draft.unwrap().facts.unwrap();
    assert_eq!(facts["overdue"], 1);
    assert_eq!(facts["examples"].as_array().unwrap().len(), 3);
    assert_eq!(facts["examples"][0]["subject"], "Tarea 1");
    assert_eq!(facts["examples"][1]["subject"], "Tarea 3");
}
