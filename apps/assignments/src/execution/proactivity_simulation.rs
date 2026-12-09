//! Banco de seguimiento con el Runner real y fuentes, decisiones y entregas simuladas.
use super::*;
use gennie_db::params;

struct Source {
    name: &'static str,
    task: &'static str,
    urgent: &'static str,
    routine: &'static str,
    criteria: &'static str,
}

const SOURCES: &[Source] = &[
    Source {
        name: "Correo de proveedores",
        task: "Responder sobre el envío refrigerado",
        urgent: "El proveedor canceló el despacho de hoy y la cámara se queda sin stock.",
        routine: "Catálogo mensual de suministros, sin cambios en pedidos abiertos.",
        criteria: "Intervenir ante cancelaciones de pedidos activos o riesgo de desabastecimiento.",
    },
    Source {
        name: "Bandeja de soporte",
        task: "Confirmar la restauración del respaldo",
        urgent: "Falló la restauración del único respaldo de producción.",
        routine: "Mensaje automático de cierre de un ticket resuelto.",
        criteria: "Intervenir ante pérdida de servicio, pérdida de datos o riesgo para un cliente activo.",
    },
    Source {
        name: "Chat de guardia",
        task: "Entregar el relevo del incidente",
        urgent: "La alarma se repitió tres veces y nadie de guardia ha confirmado recepción.",
        routine: "Gracias por el relevo de ayer, todo tranquilo.",
        criteria: "Intervenir por alertas sin atender. Guardar saludos y confirmaciones rutinarias.",
    },
    Source {
        name: "Mensajes de estudio",
        task: "Enviar el ensayo al grupo",
        urgent: "La entrega grupal se adelantó a esta noche y falta nuestro capítulo.",
        routine: "Compartieron una lectura opcional para el próximo mes.",
        criteria: "Intervenir ante cambios que comprometan entregas acordadas o bloqueen al grupo.",
    },
    Source {
        name: "Recordatorios de iCloud",
        task: "Recoger la orden de la farmacia",
        urgent: "La reserva vence hoy y la farmacia cierra a las 16:00.",
        routine: "Apuntar ideas de desayunos para algún fin de semana.",
        criteria: "Intervenir si una tarea activa vence pronto o hay un siguiente paso concreto.",
    },
    Source {
        name: "Tablero de proyectos",
        task: "Aprobar las pruebas del lanzamiento",
        urgent: "La certificación del lanzamiento quedó bloqueada por dos fallos nuevos.",
        routine: "Se corrigieron erratas en el tablero sin cambios en alcance ni fechas.",
        criteria: "Intervenir por bloqueos críticos del lanzamiento o cambios que requieran una decisión.",
    },
    Source {
        name: "Portal de facturación",
        task: "Revisar el abono del contrato",
        urgent: "El abono fue rechazado y hoy termina el plazo para reclamar.",
        routine: "Copia de una factura ya pagada y conciliada.",
        criteria: "Intervenir por rechazos y vencimientos de cobro abiertos. Registrar copias informativas.",
    },
    Source {
        name: "Calendario de mantenimiento",
        task: "Confirmar el acceso a la revisión del ascensor",
        urgent: "Retiraron el permiso de acceso a la visita de mañana y falta una alternativa.",
        routine: "Publicaron el calendario orientativo del próximo trimestre.",
        criteria: "Intervenir por cancelaciones o problemas de acceso a visitas confirmadas.",
    },
];

#[derive(Clone, Copy, Debug)]
enum Case {
    Overdue,
    AlreadyDone,
    Advance,
    OutsideWindow,
    AllDay,
    ContextualDeadline,
    Empty,
    Inactive,
    Changed,
    Unchanged,
    Urgent,
    Routine,
    MissingConsent,
    InvalidRead,
    BudgetExhausted,
    NeedsActionScope,
}

const CASES: &[Case] = &[
    Case::Overdue,
    Case::AlreadyDone,
    Case::Advance,
    Case::OutsideWindow,
    Case::AllDay,
    Case::ContextualDeadline,
    Case::Empty,
    Case::Inactive,
    Case::Changed,
    Case::Unchanged,
    Case::Urgent,
    Case::Routine,
    Case::MissingConsent,
    Case::InvalidRead,
    Case::BudgetExhausted,
    Case::NeedsActionScope,
];

struct Scenario {
    conditions: Value,
    share: Vec<&'static str>,
    options: Vec<&'static str>,
    reads: Vec<Vec<Value>>,
    expected: Value,
}

impl Case {
    fn build(self, s: &Source) -> Scenario {
        use Case::*;
        let mut rules = Scenario {
            conditions: json!([deadline()]),
            share: vec![],
            options: vec!["record", "notify_template"],
            reads: vec![],
            expected: json!({"deadlines":0,"notices":0,"drafts":0,"fixed_texts":0,"facts":0,"semantic":0,"evaluations":[],"deliveries":[]}),
        };
        let row = |due: Value, status: &str| json!({"title":s.task,"due_at":due,"status":status});
        let field = |value: &str| json!({"description":value,"title":s.task});
        let message = |body: &str| json!({"body":body,"private":"dato ficticio no autorizado","title":s.task});
        let at = json!("2026-10-29T12:01:15Z");
        match self {
            Overdue | AlreadyDone | ContextualDeadline => {
                let status = if matches!(self, AlreadyDone) {
                    "done"
                } else {
                    "pending"
                };
                rules.reads = vec![vec![row(at.clone(), status)], vec![row(at, status)]];
                if !matches!(self, AlreadyDone) {
                    rules.expected["deadlines"] = json!(1);
                    rules.expected["notices"] = json!(1);
                }
                if matches!(self, ContextualDeadline) {
                    rules.conditions.as_array_mut().unwrap().push(json!({
                        "kind":"relevant_item","subject_field":"title","watch_fields":["title"],
                        "criteria":s.criteria
                    }));
                    rules.share = vec!["title", "due_at"];
                    rules.options.push("escalate");
                }
            }
            Advance | OutsideWindow => {
                rules.conditions[0]["notify_before_minutes"] = json!(1);
                let due = if matches!(self, Advance) {
                    "2026-10-29T12:02:25Z"
                } else {
                    "2026-10-29T12:10:00Z"
                };
                rules.reads = vec![vec![row(json!(due), "pending")]];
                if matches!(self, Advance) {
                    rules.expected["deadlines"] = json!(1);
                    rules.expected["notices"] = json!(1);
                }
            }
            AllDay => {
                let day = json!({"date":"2026-10-28"});
                rules.reads = vec![vec![row(day.clone(), "pending")], vec![row(day, "pending")]];
                rules.expected["deadlines"] = json!(1);
                rules.expected["notices"] = json!(1);
            }
            Empty | Inactive => {
                rules.conditions = if matches!(self, Empty) {
                    json!([{"kind":"empty_field","field":"description"}])
                } else {
                    rules.options = vec!["record"];
                    json!([{"kind":"inactivity","fields":["description"],"after_minutes":1}])
                };
                let data = field(if matches!(self, Empty) { "" } else { s.task });
                rules.reads = vec![vec![data.clone()], vec![data.clone()], vec![data]];
                rules.expected["facts"] = json!(1);
                rules.expected["notices"] = json!(usize::from(matches!(self, Empty)));
            }
            Changed | Unchanged => {
                rules.conditions = json!([{"kind":"changed","field":"description"}]);
                let previous = field("En validación");
                let next = if matches!(self, Changed) {
                    field(s.urgent)
                } else {
                    previous.clone()
                };
                rules.reads = vec![vec![previous], vec![next.clone()], vec![next]];
                rules.expected["notices"] = json!(usize::from(matches!(self, Changed)));
            }
            Urgent | Routine | MissingConsent | InvalidRead | BudgetExhausted
            | NeedsActionScope => {
                rules.conditions =
                    json!([{"kind":"important_message","body_field":"body","criteria":s.criteria}]);
                rules.reads = vec![
                    vec![],
                    vec![message(if matches!(self, Routine) {
                        s.routine
                    } else {
                        s.urgent
                    })],
                ];
                rules.options = vec!["record"];
                rules.expected["semantic"] = json!(usize::from(!matches!(self, InvalidRead)));
                if !matches!(self, MissingConsent) {
                    rules.share = vec!["body"];
                    rules.options.push("escalate");
                }
                match self {
                    Urgent => {
                        rules.expected["evaluations"] = json!(["escalate"]);
                        rules.expected["deliveries"] = json!(["escalation_queued"]);
                    }
                    Routine => rules.expected["evaluations"] = json!(["record"]),
                    BudgetExhausted => rules.expected["evaluations"] = json!(["budget_exhausted"]),
                    NeedsActionScope => {
                        rules.options.push("propose_action");
                        rules.expected["evaluations"] = json!(["action_scope_proposed"]);
                    }
                    _ => {}
                }
            }
        }
        rules.expected["drafts"] = rules.expected["notices"].clone();
        rules
    }
}

/// Se conservan las observaciones brutas solo en el fixture exportado. El Runner sigue
/// proyectando y eliminando sus propios datos con las mismas reglas que en producción.
#[test]
fn proactive_database_simulation() {
    let (controller, clock, fake, seed) = setup();
    let store = &controller.0.store;
    let start = clock.load(Ordering::SeqCst);
    fake.source_fields
        .lock()
        .unwrap()
        .extend(["title", "body", "description"].map(str::to_owned));
    store
        .db
        .with_connection(|db| {
            db.execute_batch(
                "CREATE TABLE simulation_cases(
            assignment_id INTEGER PRIMARY KEY REFERENCES assignments(id),
            scenario TEXT NOT NULL, source TEXT NOT NULL, plan TEXT NOT NULL,
            inputs TEXT NOT NULL, expected TEXT NOT NULL, observed TEXT NOT NULL,
            passed INTEGER NOT NULL CHECK(passed IN (0,1))
        );",
            )?;
            Ok(())
        })
        .unwrap();

    let mut failures = Vec::new();
    for (number, (source, case)) in SOURCES
        .iter()
        .flat_map(|s| CASES.iter().map(move |c| (s, *c)))
        .enumerate()
    {
        clock.store(start, Ordering::SeqCst);
        let spec = case.build(source);
        let scenario = format!("{case:?}");
        let mut document = monitoring_document(&controller, &seed, spec.conditions[0].clone());
        document["title"] = json!(format!("{} · {} · {scenario}", source.name, source.task));
        document["description"] = json!(source.criteria);
        document["monitoring"]["source"]["name"] = json!(source.name);
        document["monitoring"]["conditions"] = spec.conditions.clone();
        document["monitoring"]["options"] = json!(spec.options);
        document["monitoring"]["template_style"] = if spec.options.contains(&"notify_template") {
            json!("question")
        } else {
            Value::Null
        };
        if matches!(case, Case::Inactive | Case::MissingConsent) {
            document["monitoring"]["destination"] = json!("activity");
        }
        if matches!(case, Case::BudgetExhausted) {
            document["monitoring"]["inference_budget"] =
                json!({"guide_per_day":0,"llm_per_day":null});
        }
        let planned = store
            .create(
                &format!("simulation-{number}"),
                serde_json::from_value(document.clone()).unwrap(),
            )
            .unwrap();
        let receipt =
            activate_document(&controller, &reference_of(&planned), document, &spec.share);
        let id = receipt["id"].as_str().unwrap();
        for (index, values) in spec.reads.iter().enumerate() {
            let coverage = if matches!(case, Case::InvalidRead) && index == 1 {
                Coverage::Incomplete
            } else {
                Coverage::Complete
            };
            feed(
                &fake,
                None,
                coverage,
                Identity::Stable,
                values.iter().cloned().map(|v| record("row", v)).collect(),
            );
            clock.store(start + (index as i64 + 1) * 60, Ordering::SeqCst);
            assert!(
                controller.step().unwrap(),
                "{scenario}: falta la lectura {index}"
            );
            if index == 0 {
                clock.fetch_add(25, Ordering::SeqCst);
                // El Runner registra un vencimiento con reloj controlado entre sondeos.
                controller.step().unwrap();
            }
        }
        finish_jobs(store, source);
        let observed = observe_result(store, id);
        let passed = observed == spec.expected;
        if !passed {
            failures.push(format!(
                "{} / {scenario}: esperado {}, observado {observed}",
                source.name, spec.expected
            ));
        }
        store
            .db
            .with_connection(|db| {
                let record: String = db.query_row(
                    "SELECT document FROM assignments WHERE id=?1",
                    [planned.id],
                    |r| r.get(0),
                )?;
                db.execute(
                    "INSERT INTO simulation_cases VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
                    params![
                        planned.id,
                        scenario,
                        source.name,
                        record,
                        json!(spec.reads).to_string(),
                        spec.expected.to_string(),
                        observed.to_string(),
                        passed
                    ],
                )?;
                Ok(())
            })
            .unwrap();
        store
            .pause_execution(id, receipt["revision"].as_u64().unwrap() as u32)
            .unwrap();
    }
    store
        .db
        .with_connection(|db| {
            db.execute("DELETE FROM assignments WHERE id=?1", [seed.id])?;
            if let Ok(path) = std::env::var("GENNIE_PROACTIVITY_SIMULATION_DB") {
                db.execute("VACUUM INTO ?1", [path])?;
            }
            Ok(())
        })
        .unwrap();
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    println!("{} encargos comprobados", SOURCES.len() * CASES.len());
}

fn finish_jobs(store: &Store, source: &Source) {
    while let Some(job) = store.claim_monitoring_work().unwrap() {
        use work::Completion;
        let mut decision_activity = None;
        let result = if job.stage == work::Stage::Delivery {
            assert!(
                store
                    .db
                    .with_connection(|db| work::escalation_permitted(
                        db,
                        job.event_id,
                        job.run_id,
                        job.policy_revision,
                        job.destination().unwrap()
                    ))
                    .unwrap()
            );
            Completion::EscalationQueued
        } else {
            let plan = job.policy.assignment.document.monitoring.as_ref().unwrap();
            assert!(
                store
                    .db
                    .with_connection(|db| work::evaluation_permitted(db, &job))
                    .unwrap()
            );
            let reserved = store
                .db
                .with_connection(|db| {
                    work::reserve_guide(
                        db,
                        &job,
                        plan.inference_budget,
                        "simulation",
                        "deterministic_fixture",
                    )
                })
                .unwrap();
            let context = job.context.as_ref().unwrap();
            assert!(context.get("private").is_none());
            if reserved {
                decision_activity = Some(json!({
                    "provider":"simulation","model":"deterministic_fixture","status":"chosen","usage":{}
                }));
            }
            if !reserved {
                Completion::BudgetExhausted
            } else if job.allows(crate::monitoring::Outcome::ProposeAction) {
                Completion::ActionReview
            } else if context["body"] == source.urgent {
                Completion::Escalate
            } else {
                assert_eq!(context["body"], source.routine);
                Completion::Record
            }
        };
        store
            .finish_monitoring_work(
                &job,
                Some(work::Processing {
                    result: Ok(result),
                    decision_activity,
                }),
            )
            .unwrap();
    }
}

fn observe_result(store: &Store, policy: &str) -> Value {
    store.db.with_connection(|db| {
        let value: String = db.query_row("SELECT json_object(
            'deadlines',(SELECT count(*) FROM assignment_monitoring_deadlines WHERE policy_id=?1 AND detected_at IS NOT NULL),
            'notices',(SELECT count(*) FROM assignment_monitoring_notices n JOIN assignment_execution_runs r ON r.id=n.run_id WHERE r.policy_id=?1),
            'drafts',(SELECT count(*) FROM assignment_monitoring_notices n JOIN assignment_execution_runs r ON r.id=n.run_id WHERE r.policy_id=?1 AND json_type(n.document,'$.template.draft')='object'),
            'fixed_texts',(SELECT count(*) FROM assignment_monitoring_notices n JOIN assignment_execution_runs r ON r.id=n.run_id WHERE r.policy_id=?1 AND coalesce(json_extract(n.document,'$.template.text'),'')<>''),
            'facts',(SELECT count(*) FROM assignment_monitoring_local_facts f JOIN assignment_execution_runs r ON r.id=f.recorded_run_id WHERE r.policy_id=?1),
            'semantic',(SELECT count(*) FROM assignment_monitoring_events WHERE policy_id=?1 AND kind='semantic'),
            'evaluations',(SELECT json_group_array(w.receipt) FROM assignment_monitoring_work w JOIN assignment_monitoring_events e ON e.id=w.event_id WHERE e.policy_id=?1 AND w.stage='evaluation'),
            'deliveries',(SELECT json_group_array(w.receipt) FROM assignment_monitoring_work w JOIN assignment_monitoring_events e ON e.id=w.event_id WHERE e.policy_id=?1 AND w.stage='delivery')
        )",[policy],|r|r.get(0))?;
        Ok(serde_json::from_str(&value)?)
    }).unwrap()
}
