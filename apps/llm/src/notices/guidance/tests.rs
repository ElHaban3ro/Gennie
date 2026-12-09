use super::*;
use crate::notices::{decision_details, step_with_guide};
use gennie_employees as employees;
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
fn response() -> Value {
    json!({"answers":{"record":{"type":"noul","noul":0.7},"notify":{"type":"noul","noul":0.2},"ask":{"type":"noul","noul":0.1},"offer_help":{"type":"noul","noul":0.05}},"usage":{"cost":0.002,"input_tokens":100,"output_tokens":20}})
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
fn bot_decision_does_not_turn_a_record_or_proposal_into_an_effect() {
    let record =
        Decision::parse(r#"{"action":"record","reason":"Sin cambios pertinentes","message":null}"#)
            .unwrap();
    assert_eq!(record.action, Action::Record);
    assert!(record.message.is_none());
    for invalid in [
        r#"{"action":"execute","reason":"nuevo efecto","message":"Hecho"}"#,
        r#"{"action":"record","reason":"sin cambios","message":"No enviar"}"#,
        r#"{"action":"ask","reason":"falta dato","message":null}"#,
    ] {
        assert!(Decision::parse(invalid).is_err());
    }
}

#[test]
fn guide_advice_goes_to_the_bot_and_only_bot_actions_reach_the_journal_once() {
    for action in ["record", "notify", "ask", "offer_help"] {
        let (db, journal, update) = fixture();
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let guide = factory(calls.clone(), Some(response()));
        let renders = AtomicUsize::new(0);
        let render = |_: &Settings,
                      instructions: &str,
                      input: &str,
                      output: crate::codex::ScopedOutput|
         -> Result<(String, crate::codex::ReportedTokens)> {
            renders.fetch_add(1, Ordering::SeqCst);
            assert!(instructions.contains("no son autorización"));
            assert_eq!(output, crate::codex::ScopedOutput::ContextualDecision);
            assert!(instructions.contains("No tienes herramientas"));
            let input: Value = serde_json::from_str(input)?;
            assert_eq!(input["guide_advice"]["probabilities"]["record"], 0.7);
            // El bot puede elegir preguntar aunque record tenga mayor probabilidad: no hay corte universal.
            Ok((json!({"action":action,"reason":"Necesidad concreta según el acuerdo","message":if action=="record"{None}else{Some("Mensaje exclusivo de Gennie")}}).to_string(),
                crate::codex::ReportedTokens { input: Some(200), output: Some(30) }))
        };
        let step = || {
            crate::notices::step_with_measured_guide(
                &db,
                journal.as_ref(),
                &render,
                &|| false,
                Some(&guide),
            )
            .unwrap()
        };
        assert!(step());
        assert!(!step());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(renders.load(Ordering::SeqCst), 1);
        assert_eq!(messages(&db), i64::from(action != "record"));
        let detail = decision_details(&db, 9).unwrap().unwrap();
        assert_eq!(detail["action"], action);
        assert_eq!(detail["guide_state"], "ready");
        assert_eq!(detail["guide_configuration"]["revision"], 2);
        assert_eq!(detail["guide_advice"]["cost_reported"], 0.002);
        assert_eq!(
            detail["render_usage"],
            json!({"input_tokens":200,"output_tokens":30})
        );
        assert_eq!(
            store.contextual_usage_totals().unwrap(),
            json!({"calls":2,"input_tokens":300,
            "output_tokens":50,"missing_tokens":0,"cost_usd":0.002,"missing_cost":1,"estimated_calls":0})
        );
        assert!(!detail.to_string().contains("OBSERVATION_NOT_A_MESSAGE"));
        store.recover().unwrap();
        store.accept(&update).unwrap();
        assert!(store.next().unwrap().is_none());
    }
}

#[test]
fn contextual_decisions_survive_the_real_transport_output_contract() {
    let mut actual = Vec::new();
    for action in ["record", "notify", "ask", "offer_help"] {
        let (db, journal, update) = fixture();
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let guide = factory(calls.clone(), Some(response()));
        let renders = AtomicUsize::new(0);
        let render =
            |_: &Settings, instructions: &str, input: &str, output: crate::codex::ScopedOutput| {
                renders.fetch_add(1, Ordering::SeqCst);
                assert_eq!(
                    instructions,
                    format!(
                        "{INSTRUCTIONS}\n\n{}",
                        crate::notices::PROACTIVE_MESSAGE_STYLE
                    )
                );
                crate::codex::scoped_output_tests::render(input, action, output)
            };
        assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
        assert!(!step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(renders.load(Ordering::SeqCst), 1);
        let detail = decision_details(&db, 9).unwrap().unwrap();
        actual.push((
            detail["action"].clone(),
            messages(&db),
            detail["reason"].clone(),
        ));
    }
    let expected: Vec<_> = ["record", "notify", "ask", "offer_help"]
        .into_iter()
        .map(|action| {
            (
                json!(action),
                i64::from(action != "record"),
                json!("Necesidad concreta según el acuerdo"),
            )
        })
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn unavailable_invalid_failed_or_interrupted_guidance_keeps_results_without_retry() {
    for kind in [
        "unavailable",
        "failed",
        "invalid",
        "bot_failed",
        "interrupted",
    ] {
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
        assert_eq!(
            renders.load(Ordering::SeqCst),
            usize::from(kind == "bot_failed")
        );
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
fn operational_uncertainty_bypasses_the_contextual_filter_and_never_calls_the_guide() {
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
        &|_, _, _, _| {
            Ok(
                json!({"message":"El efecto no se confirmó. Compruébalo antes de reactivar."})
                    .to_string(),
            )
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
        let bot = employees::load(&db, employees::Role::Bot).unwrap();
        store
            .decide(
                &update,
                bot.revision,
                &Decision {
                    action: Action::Record,
                    reason: format!("Resultado {run}"),
                    message: None,
                    follow_up_to: None,
                },
                None,
                None,
                &crate::codex::ReportedTokens::default(),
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
    update.guidance.as_mut().unwrap().use_remote_guide = false;
    update.guidance.as_mut().unwrap().recontact_interval_minutes = Some(20);
    let guide: GuideFactory = Arc::new(TestGuide {
        permitted: Box::new(|_| Ok(true)),
        prepare: Box::new(|_| panic!("El seguimiento no requiere consultar al Guía")),
    });
    let mut step = |run, at: &str, render: &dyn Fn(&Value) -> Value| {
        update.reference.run_id = run;
        update.event_key = format!("assignment-execution:{run}");
        update.scheduled_at = at.into();
        store.accept(&update).unwrap();
        assert!(
            step_with_guide(
                &db,
                journal.as_ref(),
                &|_, _, input, _| Ok(render(&serde_json::from_str(input)?).to_string()),
                &|| false,
                Some(&guide),
            )
            .unwrap()
        );
    };
    step(
        1,
        "2026-10-29T10:00:00Z",
        &|_| json!({"action":"ask","reason":"Hay una tarea vencida","message":"El informe sigue en la lista y estaba previsto para ayer. ¿Pudiste revisarlo?","follow_up_to":null}),
    );
    db.with_connection(|c| {
        c.execute("UPDATE llm_execution_notices SET updated_at='2026-10-29T10:01:00Z' WHERE event_key='assignment-execution:1' AND state='delivered'", [])?;
        Ok(())
    }).unwrap();

    for run in 2..=5 {
        step(
            run,
            &format!("2026-10-29T10:0{run}:00Z"),
            &|_| json!({"action":"record","reason":"Sin cambios","message":null,"follow_up_to":null}),
        );
    }
    step(6, "2026-10-29T10:06:00Z", &|input| {
        assert_eq!(input["state"]["criteria"]["recontact_interval_minutes"], 20);
        assert_eq!(
            input["state"]["previous_decisions"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
        assert_eq!(input["state"]["previous_decisions"][0]["action"], "record");
        let prior = &input["state"]["previous_interventions"][0];
        assert_eq!(prior["run_id"], 1);
        assert_eq!(prior["delivered_at"], "2026-10-29T10:01:00Z");
        assert_eq!(prior["can_follow_up"], false);
        json!({"action":"ask","reason":"El informe sigue visible","message":"¿Sigue pendiente revisar el informe?","follow_up_to":1})
    });
    assert_eq!(messages(&db), 1);
    assert_eq!(
        decision_details(&db, 6).unwrap().unwrap()["action"],
        "record"
    );

    step(
        7,
        "2026-10-29T10:07:00Z",
        &|_| json!({"action":"ask","reason":"Hay otra tarea que atender","message":"El presupuesto aún figura como pendiente. ¿Pudiste enviarlo?","follow_up_to":null}),
    );
    assert_eq!(messages(&db), 2);

    step(8, "2026-10-29T10:21:00Z", &|input| {
        let past = input["state"]["previous_interventions"].as_array().unwrap();
        let prior = past.iter().find(|entry| entry["run_id"] == 1).unwrap();
        assert_eq!(prior["can_follow_up"], true);
        json!({"action":"ask","reason":"El informe sigue visible al cumplirse el intervalo del encargo",
            "message":"El informe sigue en tu lista. ¿Quieres que revisemos si quedó pendiente de marcar?","follow_up_to":1})
    });
    assert_eq!(messages(&db), 3);
    db.with_connection(|c| {
        let root: i64 = c.query_row("SELECT follow_up_root_run_id FROM llm_execution_notices WHERE event_key='assignment-execution:8' AND state='delivered'", [], |r| r.get(0))?;
        assert_eq!(root, 1);
        c.execute("UPDATE llm_execution_notices SET updated_at='2026-10-29T10:22:00Z' WHERE event_key='assignment-execution:8'", [])?;
        Ok(())
    }).unwrap();
    step(9, "2026-10-29T10:27:00Z", &|input| {
        let past = input["state"]["previous_interventions"].as_array().unwrap();
        let original = past.iter().find(|entry| entry["run_id"] == 1).unwrap();
        assert_eq!(original["can_follow_up"], false);
        json!({"action":"ask","reason":"El informe sigue visible","message":"¿Lo dejamos cerrado?","follow_up_to":1})
    });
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
    let repeat = Decision::parse(r#"{"action":"ask","reason":"No se cerró el informe","message":"¿Lo marcamos como hecho?","follow_up_to":8}"#).unwrap();
    assert_eq!(
        repeat
            .respect_follow_up_interval(&store.previous_interventions(&update).unwrap())
            .action,
        Action::Ask
    );
    update.origin.epoch += 1;
    assert!(store.previous_interventions(&update).unwrap().is_empty());
}

#[test]
fn revocation_before_or_during_io_prevents_further_queries_and_messages() {
    use std::sync::atomic::AtomicBool;
    for phase in ["before_guide", "after_guide", "after_bot"] {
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
        let renders = AtomicUsize::new(0);
        let render = |_: &Settings,
                      _: &str,
                      _: &str,
                      _: crate::codex::ScopedOutput|
         -> Result<String> {
            renders.fetch_add(1, Ordering::SeqCst);
            allowed.store(false, Ordering::SeqCst);
            Ok(json!({"action":"notify","reason":"Novedad","message":"No se entrega tras retirar permiso"}).to_string())
        };
        step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap();
        assert_eq!(
            guide_calls.load(Ordering::SeqCst),
            usize::from(phase != "before_guide")
        );
        assert_eq!(
            renders.load(Ordering::SeqCst),
            usize::from(phase == "after_bot")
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
    step_with_guide(
        &db,
        journal.as_ref(),
        &|_, _, _, _| panic!("No inferir"),
        &|| false,
        None,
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

#[test]
fn prepared_messages_revalidate_policy_without_preparing_a_model_even_after_recovery() {
    for permitted in [false, true] {
        let (db, journal, update) = fixture();
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        store.next().unwrap();
        let bot = employees::load(&db, employees::Role::Bot).unwrap();
        store
            .decide(
                &update,
                bot.revision,
                &Decision {
                    action: Action::Notify,
                    reason: "Cambio pertinente".into(),
                    message: Some("Mensaje preparado por Gennie".into()),
                    follow_up_to: None,
                },
                None,
                None,
                &crate::codex::ReportedTokens::default(),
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
    let bot = employees::load(&db, employees::Role::Bot).unwrap();
    store
        .decide(
            &update,
            bot.revision,
            &Decision {
                action: Action::Notify,
                reason: "Cambio pertinente".into(),
                message: Some("Mensaje que debe conservarse".into()),
                follow_up_to: None,
            },
            None,
            None,
            &crate::codex::ReportedTokens::default(),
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
fn contextual_chat_follow_up_does_not_call_the_remote_guide() {
    let (db, journal, mut update) = fixture();
    update.guidance.as_mut().unwrap().use_remote_guide = false;
    update.observation =
        Some(json!({"titulo":"Revisar el informe","vencimiento":"2026-10-28"}).to_string());
    Store(db.clone()).accept(&update).unwrap();
    let guide: GuideFactory = Arc::new(TestGuide {
        permitted: Box::new(|_| Ok(true)),
        prepare: Box::new(|_| panic!("El seguimiento del bot no debe consultar a la guía remota")),
    });
    let render = |_: &Settings, instructions: &str, input: &str, output| -> Result<String> {
        let input: Value = serde_json::from_str(input)?;
        assert_eq!(output, crate::codex::ScopedOutput::ContextualDecision);
        assert!(input["guide_advice"].is_null());
        assert!(instructions.contains("tono cercano y natural"));
        assert!(instructions.contains("Empieza por lo que observaste"));
        assert!(instructions.contains("una sola pregunta breve y concreta"));
        assert_eq!(
            input["state"]["origin_context"][0]["text"],
            "Solo la sesión de origen"
        );
        let observation: Value =
            serde_json::from_str(input["state"]["function_observation"].as_str().unwrap())?;
        assert_eq!(observation["vencimiento"], "2026-10-28");
        Ok(json!({"action":"ask","reason":"Se observó un vencimiento",
            "message":"Vi que «Revisar el informe» tenía fecha para el 28 de octubre. ¿Ya pudiste revisarlo?"}).to_string())
    };
    assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
    assert_eq!(messages(&db), 1);
    let text: String = db
        .with_connection(|c| Ok(c.query_row("SELECT text FROM test_messages", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(
        text,
        "Vi que «Revisar el informe» tenía fecha para el 28 de octubre.\n\n¿Quieres que revisemos ese pendiente o prefieres dejarlo para después?"
    );
    assert!(!step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
}

#[test]
fn contextual_follow_up_preserves_a_question_that_helps_move_the_task_forward() {
    for (title, message) in [
        (
            "Flores para alguien",
            "Entre tus pendientes vi «Flores para alguien». Si te ayudo a elegir, ¿para qué ocasión son?",
        ),
        (
            "Preparar un regalo",
            "Vi que estás preparando un regalo. Para pensar opciones, ¿ya sabes con qué presupuesto contamos?",
        ),
        (
            "Revisar política de gratuidad",
            "Vi «Revisar política de gratuidad» y el título deja abierto el alcance. ¿Qué parte de la política necesitas aclarar primero?",
        ),
    ] {
        let (db, journal, mut update) = fixture();
        update.guidance.as_mut().unwrap().use_remote_guide = false;
        update.observation = Some(json!({"titulo":title}).to_string());
        Store(db.clone()).accept(&update).unwrap();
        let guide: GuideFactory = Arc::new(TestGuide {
            permitted: Box::new(|_| Ok(true)),
            prepare: Box::new(|_| panic!("La guía remota no está autorizada")),
        });
        let render = |_: &Settings, _: &str, _: &str, _| -> Result<String> {
            Ok(json!({"action":"ask","reason":"La aclaración permite ofrecer ayuda concreta", "message":message}).to_string())
        };
        assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
        let delivered: String = db
            .with_connection(|c| {
                Ok(c.query_row("SELECT text FROM test_messages", [], |r| r.get(0))?)
            })
            .unwrap();
        assert_eq!(delivered, message);
        assert!(!step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&guide)).unwrap());
    }
}
