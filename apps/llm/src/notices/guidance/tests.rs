use super::*;
use crate::notices::{decision_details, step_with_guide};
use std::sync::atomic::{AtomicUsize, Ordering};
fn fixture() -> (Database, Arc<crate::notices::tests::Journal>, Update) {
    let (db, journal, mut update) = crate::notices::tests::fixture();
    update.state = "succeeded".into();
    update.reference.state = "succeeded".into();
    update.code = "reported_success".into();
    update.guidance = Some(Guidance {
        use_remote_guide: true,
        objective: "Detectar cambios útiles".into(),
        scope: "Solo novedades de esta fuente".into(),
        signals: vec!["¿Cambió algo que requiera ayuda?".into()],
        decision_guidance: "No repitas preguntas pendientes; respeta aplazamientos".into(),
        recontact_interval_minutes: None,
    });
    (db, journal, update)
}
fn response_for(action: &str) -> Value {
    json!({"choice":action,"usage":{"cost_reported":0.002,"input_tokens":100,"output_tokens":20}})
}
fn response() -> Value {
    response_for("notify")
}
type Permission = Box<dyn Fn(&Update) -> Result<bool> + Send + Sync>;
type Preparation = Box<dyn Fn(&Update) -> Result<GuideInvocation> + Send + Sync>;
struct TestGuide {
    permitted: Permission,
    prepare: Preparation,
}
impl Guide for TestGuide {
    fn permitted(&self, update: &Update) -> Result<bool> {
        (self.permitted)(update)
    }
    fn prepare(&self, update: &Update) -> Result<GuideInvocation> {
        (self.prepare)(update)
    }
}
fn factory(calls: Arc<AtomicUsize>, output: Option<Value>) -> GuideFactory {
    Arc::new(TestGuide {
        permitted: Box::new(|_| Ok(true)),
        prepare: Box::new(move |_| {
            let calls = calls.clone();
            let output = output.clone();
            Ok(GuideInvocation {
                provider: "openrouter",
                model: "typesafe/jev-1.14".into(),
                revision: 2,
                evaluate: Box::new(move |state, questions| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(questions.as_object().unwrap().len(), 4);
                    assert_eq!(
                        state["origin_context"][0]["text"],
                        "Solo la sesión de origen"
                    );
                    output.ok_or_else(|| "FREE_PRIVATE_GUIDE_ERROR".into())
                }),
            })
        }),
    })
}
fn messages(db: &Database) -> i64 {
    db.with_connection(|c| Ok(c.query_row("SELECT count(*) FROM test_messages", [], |r| r.get(0))?))
        .unwrap()
}
#[test]
fn a_decisions_intervention_reserves_one_turn_only_to_draft_its_notice() {
    let (db, journal, mut update) = fixture();
    update.observation = Some(json!({"titulo":"Flores para una ocasión"}).to_string());
    Store(db.clone()).accept(&update).unwrap();
    let guide = factory(Arc::new(AtomicUsize::new(0)), Some(response_for("ask")));
    let drafts = AtomicUsize::new(0);
    let expected =
        "Vi lo de las flores. Si te sirve, puedo ayudarte a elegir. ¿Para qué ocasión son?";
    let render = |_: &Settings, _: &str, _: &str, _| -> Result<String> {
        drafts.fetch_add(1, Ordering::SeqCst);
        Ok(json!({"message":expected}).to_string())
    };
    assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
    let detail = decision_details(&db, 9).unwrap().unwrap();
    assert_eq!(detail["action"], "ask");
    assert_eq!(detail["render_attempted"], true);
    assert_eq!(drafts.load(Ordering::SeqCst), 1);
    assert_eq!(messages(&db), 1);
    assert_eq!(crate::notices::tests::messages(&db), [expected]);
}

#[test]
fn an_invalid_question_stays_in_activity_without_a_fixed_reply() {
    for draft in [
        "¿En qué zona necesitas el servicio?",
        "Vi lo del aseo. ¿Qué tipo de ayuda necesitas y en qué zona?",
        "El Guía me señaló lo del aseo. ¿En qué zona te interesa buscar?",
    ] {
        let (db, journal, mut update) = fixture();
        update.observation = Some(json!({"titulo":"Buscar un servicio de aseo"}).to_string());
        Store(db.clone()).accept(&update).unwrap();
        let guide = factory(Arc::new(AtomicUsize::new(0)), Some(response_for("ask")));
        let render = |_: &Settings, _: &str, _: &str, _| -> Result<String> {
            Ok(json!({"message":draft}).to_string())
        };
        assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
        assert!(crate::notices::tests::messages(&db).is_empty());
    }
}

#[test]
fn decisions_is_the_only_classifier_and_silence_never_reserves_a_draft() {
    for action in ["record", "notify", "ask", "offer_help"] {
        let (db, journal, update) = fixture();
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let guide = factory(calls.clone(), Some(response_for(action)));
        let render = |_: &Settings, _: &str, input: &str, output| {
            assert_ne!(action, "record");
            assert_eq!(output, crate::codex::ScopedOutput::Message);
            assert_eq!(serde_json::from_str::<Value>(input)?["action"], action);
            Ok((
                json!({"message":if action == "ask" {
                    "Puedo ayudarte a revisar ese pendiente. ¿Qué parte quieres resolver primero?"
                } else { "Texto según la decisión" }})
                .to_string(),
                crate::codex::ReportedTokens {
                    input: Some(200),
                    output: Some(30),
                },
            ))
        };
        assert!(
            crate::notices::step_with_measured_guide(
                &db,
                journal.as_ref(),
                &render,
                &|| false,
                Some(&guide)
            )
            .unwrap()
        );
        assert!(
            !crate::notices::step_with_measured_guide(
                &db,
                journal.as_ref(),
                &render,
                &|| false,
                Some(&guide)
            )
            .unwrap()
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(messages(&db), i64::from(action != "record"));
        let detail = decision_details(&db, 9).unwrap().unwrap();
        assert_eq!(detail["action"], action);
        assert_eq!(detail["guide_state"], "ready");
        assert_eq!(detail["guide_configuration"]["revision"], 2);
        assert_eq!(detail["guide_advice"]["cost_reported"], 0.002);
        let drafted = i64::from(action != "record");
        assert_eq!(detail["render_attempted"], drafted == 1);
        assert_eq!(
            store.contextual_usage_totals().unwrap(),
            json!({"calls":1+drafted,"input_tokens":100+200*drafted,
            "output_tokens":20+30*drafted,"missing_tokens":0,"cost_usd":0.002,"missing_cost":drafted,"estimated_calls":0})
        );
        assert!(!detail.to_string().contains("OBSERVATION_NOT_A_MESSAGE"));
        store.recover().unwrap();
        store.accept(&update).unwrap();
        assert!(store.next().unwrap().is_none());
    }
}

#[test]
fn unavailable_invalid_failed_or_interrupted_guidance_keeps_results_without_retry() {
    for kind in ["unavailable", "failed", "invalid", "interrupted"] {
        let (db, journal, update) = fixture();
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let output = match kind {
            "failed" => None,
            "invalid" => Some(json!({"answers":{"unknown":{},"wrong":{},"keys":{},"only":{}}})),
            _ => Some(response()),
        };
        let guide = factory(calls.clone(), output);
        let renders = AtomicUsize::new(0);
        let render =
            |_: &Settings, _: &str, _: &str, _: crate::codex::ScopedOutput| -> Result<String> {
                renders.fetch_add(1, Ordering::SeqCst);
                Err("FREE_PRIVATE_BOT_ERROR".into())
            };
        if kind == "interrupted" {
            store.next().unwrap();
            let invocation = guide.prepare(&update).unwrap();
            store.reserve_guide(&update, &invocation).unwrap();
            store.recover().unwrap();
        } else {
            step_with_guide(
                &db,
                journal.as_ref(),
                &render,
                &|| false,
                if kind == "unavailable" {
                    None
                } else {
                    Some(&guide)
                },
            )
            .unwrap();
        }
        assert_eq!(messages(&db), 0);
        assert_eq!(renders.load(Ordering::SeqCst), 0);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            usize::from(!["unavailable", "interrupted"].contains(&kind))
        );
        store.recover().unwrap();
        assert!(!step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
        let detail = decision_details(&db, 9).unwrap().unwrap();
        assert_eq!(detail["action"], "record");
        assert!(!detail.to_string().contains("FREE_PRIVATE"));
    }
}

#[test]
fn legacy_operational_uncertainty_is_drafted_without_calling_the_guide() {
    let (db, journal, mut update) = fixture();
    update.state = "uncertain".into();
    update.reference.state = "uncertain".into();
    update.code = "effect_unconfirmed".into();
    Store(db.clone()).accept(&update).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let guide = factory(calls.clone(), Some(response()));
    step_with_guide(
        &db,
        journal.as_ref(),
        &|_, instructions, input, _| {
            assert_eq!(instructions, super::super::INSTRUCTIONS);
            assert!(input.contains("effect_unconfirmed"));
            Ok(json!({"message":"La revisión del buzón quedó pausada porque falta comprobar el resultado."}).to_string())
        },
        &|| false,
        Some(&guide),
    )
    .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(messages(&db), 1);
    assert_eq!(
        decision_details(&db, 9).unwrap().unwrap()["guide_state"],
        "bypassed"
    );
}

#[test]
fn reservations_and_decision_commit_failures_never_repeat_a_remote_call() {
    for fail_reservation in [false, true] {
        let (db, journal, update) = fixture();
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        db.with_connection(|c| {c.execute_batch(if fail_reservation{"CREATE TRIGGER fail_guide BEFORE UPDATE OF guide_attempted_at ON llm_execution_notices BEGIN SELECT RAISE(ABORT,'fixture'); END;"}else{"CREATE TRIGGER fail_guide BEFORE UPDATE OF notice_action ON llm_execution_notices BEGIN SELECT RAISE(ABORT,'fixture'); END;"})?;Ok(())}).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let guide = factory(calls.clone(), Some(response()));
        let _ = step_with_guide(
            &db,
            journal.as_ref(),
            &|_, _, _, _| {
                Ok(
                    json!({"action":"notify","reason":"Novedad útil","message":"Solo Gennie"})
                        .to_string(),
                )
            },
            &|| false,
            Some(&guide),
        );
        assert_eq!(calls.load(Ordering::SeqCst), usize::from(!fail_reservation));
        assert_eq!(messages(&db), 0);
        db.with_connection(|c| {
            c.execute_batch("DROP TRIGGER fail_guide")?;
            Ok(())
        })
        .unwrap();
        store.recover().unwrap();
        assert!(
            !step_with_guide(
                &db,
                journal.as_ref(),
                &|_, _, _, _| panic!("No repetir"),
                &|| false,
                Some(&guide)
            )
            .unwrap()
        );
    }
}

#[test]
fn previous_context_is_bounded_to_consented_same_policy_revision_and_origin() {
    let (db, _, mut update) = fixture();
    let store = Store(db.clone());
    for run in 1..=8 {
        update.reference.run_id = run;
        update.event_key = format!("assignment-execution:{run}");
        update.observation = Some("🦀".repeat(8000));
        if run == 7 {
            update.reference.policy_revision = 3;
        } else {
            update.reference.policy_revision = 2;
        }
        if run == 8 {
            update.origin.epoch = 2;
        } else {
            update.origin.epoch = 1;
        }
        store.accept(&update).unwrap();
        store.next().unwrap();
        store
            .decide(
                &update,
                &Decision {
                    action: Action::Record,
                    reason: format!("Resultado {run}"),
                    message: None,
                    follow_up_to: None,
                },
                None,
                None,
            )
            .unwrap();
    }
    update.reference.run_id = 9;
    update.origin.epoch = 1;
    update.reference.policy_revision = 2;
    let history = store.previous_decisions(&update).unwrap();
    assert_eq!(history.len(), 3);
    let encoded = serde_json::to_string(&history).unwrap();
    assert!(!encoded.contains("Resultado 7"));
    assert!(!encoded.contains("Resultado 8"));
    assert!(history.iter().all(
        |v| v["observation"].as_str().unwrap().chars().count() <= 2000
            && v["observation_truncated"] == true
    ));
    assert!(
        history
            .iter()
            .map(|v| v.to_string().chars().count())
            .sum::<usize>()
            <= 8000
    );
}

#[test]
fn follow_up_respects_the_plan_interval_even_after_several_silent_reads() {
    let (db, journal, mut update) = fixture();
    let store = Store(db.clone());
    update.guidance.as_mut().unwrap().recontact_interval_minutes = Some(20);
    let mut step = |run, at: &str, action: &str, title: &str| {
        let guide = factory(Arc::new(AtomicUsize::new(0)), Some(response_for(action)));
        update.reference.run_id = run;
        update.event_key = format!("assignment-execution:{run}");
        update.scheduled_at = at.into();
        update.observation = Some(json!({"titulo":title}).to_string());
        store.accept(&update).unwrap();
        assert!(
            step_with_guide(
                &db,
                journal.as_ref(),
                &|_, _, _, _| {
                    assert!(matches!(run, 1 | 7 | 8), "Redacción inesperada para {run}");
                    Ok(
                        json!({"message":"Vi un pendiente. ¿Quieres que lo revisemos juntos?"})
                            .to_string(),
                    )
                },
                &|| false,
                Some(&guide)
            )
            .unwrap()
        );
    };
    step(1, "2026-10-29T10:00:00Z", "ask", "Informe");
    db.with_connection(|c| {
        c.execute(
            "UPDATE llm_execution_notices SET updated_at='2026-10-29T10:01:00Z',
            guide_advice=json_remove(guide_advice,'$.subject'),
            rendered_text='El Guía señaló «Informe» en la revisión del encargo.'
            WHERE event_key='assignment-execution:1' AND state='delivered'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    for run in 2..=5 {
        step(
            run,
            &format!("2026-10-29T10:0{run}:00Z"),
            "record",
            "Informe",
        );
    }
    step(6, "2026-10-29T10:06:00Z", "offer_help", "Informe");
    assert_eq!(messages(&db), 1);
    assert_eq!(
        decision_details(&db, 6).unwrap().unwrap()["action"],
        "record"
    );
    step(7, "2026-10-29T10:07:00Z", "ask", "Presupuesto");
    assert_eq!(messages(&db), 2);
    step(8, "2026-10-29T10:21:00Z", "ask", "Informe");
    assert_eq!(messages(&db), 3);
    db.with_connection(|c| {
        let root: i64 = c.query_row("SELECT follow_up_root_run_id FROM llm_execution_notices WHERE event_key='assignment-execution:8' AND state='delivered'", [], |r| r.get(0))?;
        assert_eq!(root, 1);
        c.execute("UPDATE llm_execution_notices SET updated_at='2026-10-29T10:22:00Z' WHERE event_key='assignment-execution:8'", [])?;
        Ok(())
    }).unwrap();
    step(9, "2026-10-29T10:27:00Z", "ask", "Informe");
    assert_eq!(messages(&db), 3);
    update.reference.run_id = 10;
    update.scheduled_at = "2026-10-30T10:22:00Z".into();
    let latest_can_follow_up = |update: &Update| {
        store
            .previous_interventions(update)
            .unwrap()
            .into_iter()
            .find(|prior| prior.run_id == 8)
            .unwrap()
            .can_follow_up
    };
    assert_eq!(latest_can_follow_up(&update), Some(true));
    update.guidance.as_mut().unwrap().recontact_interval_minutes = Some(2 * 24 * 60);
    assert_eq!(latest_can_follow_up(&update), Some(false));
    update.guidance.as_mut().unwrap().recontact_interval_minutes = None;
    assert_eq!(latest_can_follow_up(&update), None);
    update.origin.epoch += 1;
    assert!(store.previous_interventions(&update).unwrap().is_empty());
}

#[test]
fn revocation_before_or_during_io_prevents_further_queries_and_messages() {
    use std::sync::atomic::AtomicBool;
    for phase in ["before_guide", "after_guide"] {
        let (db, journal, update) = fixture();
        Store(db.clone()).accept(&update).unwrap();
        let allowed = Arc::new(AtomicBool::new(phase != "before_guide"));
        let checks = allowed.clone();
        let after_guide = allowed.clone();
        let guide_calls = Arc::new(AtomicUsize::new(0));
        let count = guide_calls.clone();
        let guide: GuideFactory = Arc::new(TestGuide {
            permitted: Box::new(move |_| Ok(checks.load(Ordering::SeqCst))),
            prepare: Box::new(move |_| {
                let allowed = after_guide.clone();
                let count = count.clone();
                Ok(GuideInvocation {
                    provider: "openrouter",
                    model: "typesafe/jev-1.14".into(),
                    revision: 1,
                    evaluate: Box::new(move |_, _| {
                        count.fetch_add(1, Ordering::SeqCst);
                        if phase == "after_guide" {
                            allowed.store(false, Ordering::SeqCst);
                        }
                        Ok(response())
                    }),
                })
            }),
        });
        let render = |_: &Settings, _: &str, _: &str, _| -> Result<String> {
            panic!("No se debe invocar Codex")
        };
        step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap();
        assert_eq!(
            guide_calls.load(Ordering::SeqCst),
            usize::from(phase != "before_guide")
        );
        assert_eq!(messages(&db), 0);
        assert_eq!(
            decision_details(&db, 9).unwrap().unwrap()["action"],
            "record"
        );
    }
}

#[test]
fn legacy_receipts_migrate_without_becoming_contextual_or_repeating_prepared_output() {
    use gennie_core::AppModule;
    let (_, journal, mut update) = fixture();
    update.guidance = None;
    let db = Database::memory().unwrap();
    let module = crate::LlmModule::default();
    db.migrate("llm", &module.migrations()[..8]).unwrap();
    let store = Store(db.clone());
    store.accept(&update).unwrap();
    db.with_connection(|c|{c.execute_batch("CREATE TABLE test_messages(event_key TEXT PRIMARY KEY,text TEXT)")?;c.execute("UPDATE llm_execution_notices SET state='ready',rendered_text='Salida preparada anterior'",[])?;Ok(())}).unwrap();
    db.migrate("llm", module.migrations()).unwrap();
    store.recover().unwrap();
    let permission = crate::notices::tests::report_permission();
    step_with_guide(
        &db,
        journal.as_ref(),
        &|_, _, _, _| panic!("No inferir"),
        &|| false,
        Some(&permission),
    )
    .unwrap();
    assert_eq!(messages(&db), 1);
    let detail = decision_details(&db, 9).unwrap().unwrap();
    assert_eq!(detail["guide_state"], "not_requested");
    assert!(!serde_json::to_string(&update).unwrap().contains("guidance"));
    assert!(
        !step_with_guide(
            &db,
            journal.as_ref(),
            &|_, _, _, _| panic!("No repetir"),
            &|| false,
            None
        )
        .unwrap()
    );
}

#[test]
fn reopening_an_interrupted_valuation_keeps_advice_without_another_inference() {
    use gennie_core::AppModule;
    let (db, journal, update) = fixture();
    let store = Store(db.clone());
    store.accept(&update).unwrap();
    store.next().unwrap();
    let invocation = GuideInvocation {
        provider: "openrouter",
        model: "typesafe/jev-1.14".into(),
        revision: 4,
        evaluate: Box::new(|_, _| panic!("No red")),
    };
    store.reserve_guide(&update, &invocation).unwrap();
    store
        .finish_guide(&update, Some(&advice(response()).unwrap()), 12)
        .unwrap();
    let root = std::env::temp_dir().join(format!(
        "gennie-contextual-recovery-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("fixture.sqlite");
    db.with_connection(|c| {
        c.execute("VACUUM INTO ?1", [path.to_str().unwrap()])?;
        Ok(())
    })
    .unwrap();
    let reopened = Database::open(&path, 50).unwrap();
    reopened
        .migrate("llm", crate::LlmModule::default().migrations())
        .unwrap();
    Store(reopened.clone()).recover().unwrap();
    assert!(
        !step_with_guide(
            &reopened,
            journal.as_ref(),
            &|_, _, _, _| panic!("No repetir bot"),
            &|| false,
            None
        )
        .unwrap()
    );
    let detail = decision_details(&reopened, 9).unwrap().unwrap();
    assert_eq!(detail["action"], "record");
    assert_eq!(detail["guide_state"], "ready");
    assert_eq!(detail["failure_code"], "interrupted");
    assert_eq!(detail["guide_duration_ms"], 12);
    assert!(detail["bot_revision"].is_null());
    assert_eq!(messages(&reopened), 0);
    reopened.close().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

fn reserve_fixture_draft(store: &Store, update: &Update) {
    let guide = factory(Arc::new(AtomicUsize::new(0)), Some(response_for("notify")));
    let invocation = guide.prepare(update).unwrap();
    store.reserve_guide(update, &invocation).unwrap();
    store
        .finish_guide(update, Some(&advice(response_for("notify")).unwrap()), 1)
        .unwrap();
    let bot = employees::load(&store.0, employees::Role::Bot).unwrap();
    assert!(store.reserve_contextual_draft(update, &bot).unwrap());
}

#[test]
fn prepared_messages_revalidate_policy_without_preparing_a_model_even_after_recovery() {
    for permitted in [false, true] {
        let (db, journal, update) = fixture();
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        store.next().unwrap();
        reserve_fixture_draft(&store, &update);
        store
            .decide(
                &update,
                &Decision {
                    action: Action::Notify,
                    reason: "Cambio pertinente".into(),
                    message: Some("Mensaje preparado por Gennie".into()),
                    follow_up_to: None,
                },
                None,
                None,
            )
            .unwrap();
        store.recover().unwrap();
        let guide: GuideFactory = Arc::new(TestGuide {
            permitted: Box::new(move |_| Ok(permitted)),
            prepare: Box::new(|_| panic!("No preparar un modelo para entregar")),
        });
        step_with_guide(
            &db,
            journal.as_ref(),
            &|_, _, _, _| panic!("No inferir"),
            &|| false,
            Some(&guide),
        )
        .unwrap();
        assert_eq!(messages(&db), i64::from(permitted));
        let detail = decision_details(&db, 9).unwrap().unwrap();
        assert_eq!(
            detail["state"],
            if permitted { "delivered" } else { "discarded" }
        );
        assert_eq!(
            detail["action"],
            if permitted { "notify" } else { "record" }
        );
        assert!(
            !step_with_guide(
                &db,
                journal.as_ref(),
                &|_, _, _, _| panic!("No repetir"),
                &|| false,
                Some(&guide)
            )
            .unwrap()
        );
    }
}

#[test]
fn permission_read_failure_keeps_prepared_text_for_a_later_check_without_inference() {
    use std::sync::atomic::AtomicBool;
    let (db, journal, update) = fixture();
    let store = Store(db.clone());
    store.accept(&update).unwrap();
    store.next().unwrap();
    reserve_fixture_draft(&store, &update);
    store
        .decide(
            &update,
            &Decision {
                action: Action::Notify,
                reason: "Cambio pertinente".into(),
                message: Some("Mensaje que debe conservarse".into()),
                follow_up_to: None,
            },
            None,
            None,
        )
        .unwrap();
    let unavailable = Arc::new(AtomicBool::new(true));
    let flag = unavailable.clone();
    let guide: GuideFactory = Arc::new(TestGuide {
        permitted: Box::new(move |_| {
            if flag.load(Ordering::SeqCst) {
                Err("fixture read failure".into())
            } else {
                Ok(true)
            }
        }),
        prepare: Box::new(|_| panic!("No preparar")),
    });
    assert!(
        step_with_guide(
            &db,
            journal.as_ref(),
            &|_, _, _, _| panic!("No inferir"),
            &|| false,
            Some(&guide)
        )
        .is_err()
    );
    assert_eq!(messages(&db), 0);
    store.recover().unwrap();
    assert_eq!(decision_details(&db, 9).unwrap().unwrap()["state"], "ready");
    unavailable.store(false, Ordering::SeqCst);
    step_with_guide(
        &db,
        journal.as_ref(),
        &|_, _, _, _| panic!("No inferir"),
        &|| false,
        Some(&guide),
    )
    .unwrap();
    assert_eq!(messages(&db), 1);
}

#[test]
fn recurring_follow_up_without_decisions_does_not_reserve_a_bot_turn() {
    let (db, journal, mut update) = fixture();
    update.guidance.as_mut().unwrap().use_remote_guide = false;
    Store(db.clone()).accept(&update).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let guide = factory(calls.clone(), Some(response()));
    let render = |_: &Settings, _: &str, _: &str, _| -> Result<String> {
        panic!("Una revisión periódica sin Decisions no debe llegar a Codex");
    };
    assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
    let detail = decision_details(&db, 9).unwrap().unwrap();
    assert_eq!(detail["action"], "record");
    assert_eq!(detail["render_attempted"], false);
    assert_eq!(detail["guide_attempted"], false);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn the_draft_receives_only_the_subject_selected_by_decisions() {
    let (db, journal, mut update) = fixture();
    update.observation = Some(
        json!({"follow_up_comparison":{"items":[
            {"key":"Informe","group":"Trabajo"},{"key":"Flores","group":"Personal"}
        ]},"tracking":{"collection":"rows","key":"titulo"},"data":{"rows":[
            {"item":"Trabajo","data":[{"titulo":"Informe","nota":"OTRO_ASUNTO"}]},
            {"item":"Personal","data":[{"titulo":"Flores","nota":"Falta la ocasión"}]}
        ]}})
        .to_string(),
    );
    Store(db.clone()).accept(&update).unwrap();
    let guide: GuideFactory = Arc::new(TestGuide {
        permitted: Box::new(|_| Ok(true)),
        prepare: Box::new(|_| {
            Ok(GuideInvocation {
                provider: "openai",
                model: "gpt-6-luna".into(),
                revision: 2,
                evaluate: Box::new(|_, options| {
                    assert_eq!(options.as_object().unwrap().len(), 7);
                    assert!(options["ask.2"].as_str().unwrap().contains("Flores"));
                    Ok(response_for("ask.2"))
                }),
            })
        }),
    });
    assert!(
        step_with_guide(
            &db,
            journal.as_ref(),
            &|_, _, input, _| {
                let input: Value = serde_json::from_str(input)?;
                assert_eq!(input["observation"]["titulo"], "Flores");
                assert_eq!(input["action"], "ask");
                assert!(!input.to_string().contains("OTRO_ASUNTO"));
                Ok(json!({"message":"Vi que tienes pendiente lo de las flores. Si te sirve, te ayudo a elegir. ¿Para qué ocasión son?"}).to_string())
            },
            &|| false,
            Some(&guide)
        )
        .unwrap()
    );
    let text: String = db
        .with_connection(|c| Ok(c.query_row("SELECT text FROM test_messages", [], |r| r.get(0))?))
        .unwrap();
    assert!(text.starts_with("Vi que tienes pendiente lo de las flores."));
    assert!(!text.contains("Informe"));
    assert_eq!(
        decision_details(&db, 9).unwrap().unwrap()["render_attempted"],
        true
    );
}
