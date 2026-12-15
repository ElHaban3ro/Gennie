use super::*;
use crate::{LlmModule, delegation::Origin};
use gennie_core::AppModule;
use gennie_db::{SqliteConnection, params};
use std::sync::{
    Arc,
    atomic::{AtomicI64, AtomicUsize, Ordering},
};
pub(super) struct Journal {
    epoch: AtomicI64,
    commits: AtomicUsize,
}
impl ConversationJournal for Journal {
    fn activate(&self, _: &SqliteConnection, _: &str, _: &str, _: Option<&str>) -> Result<()> {
        Ok(())
    }
    fn append(&self, _: &str, _: &str, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    fn committed(&self) {
        self.commits.fetch_add(1, Ordering::SeqCst);
    }
    fn delegation_context(
        &self,
        origin: &Origin,
    ) -> Result<Option<Vec<delegation::ContextMessage>>> {
        Ok(
            (origin.conversation_id == 3 && origin.epoch == self.epoch.load(Ordering::SeqCst))
                .then(|| {
                    vec![delegation::ContextMessage {
                        speaker: "user".into(),
                        text: "Solo la sesión de origen".into(),
                        quote: None,
                    }]
                }),
        )
    }
    fn deliver_execution_notice(
        &self,
        c: &SqliteConnection,
        update: &Update,
        text: &str,
    ) -> Result<bool> {
        if update.origin.epoch != self.epoch.load(Ordering::SeqCst) {
            return Ok(false);
        }
        c.execute(
            "INSERT INTO test_messages(event_key,text) VALUES(?1,?2)",
            params![update.event_key, text],
        )?;
        Ok(true)
    }
}
pub(super) fn fixture() -> (Database, Arc<Journal>, Update) {
    let db = Database::memory().unwrap();
    db.migrate("llm", LlmModule::default().migrations())
        .unwrap();
    db.with_connection(|c| {
        c.execute_batch("CREATE TABLE test_messages(event_key TEXT PRIMARY KEY,text TEXT)")?;
        Ok(())
    })
    .unwrap();
    let journal = Arc::new(Journal {
        epoch: AtomicI64::new(1),
        commits: AtomicUsize::new(0),
    });
    let update = Update {
        template: None,
        event_key: "assignment-execution:9".into(),
        origin: Origin {
            conversation_id: 3,
            bot_id: "gennie".into(),
            epoch: 1,
            provider_thread: Some("origin".into()),
        },
        reference: Reference {
            novelty: None,
            assignment_id: 4,
            instance_id: "a".repeat(32),
            policy_id: "policy-fixture".into(),
            policy_revision: 2,
            run_id: 9,
            state: "uncertain".into(),
        },
        title: "Revisión de novedades".into(),
        scheduled_at: "2026-10-29T13:00:00Z".into(),
        state: "uncertain".into(),
        code: "effect_unconfirmed".into(),
        observation: Some("OBSERVATION_NOT_A_MESSAGE".into()),
        observation_truncated: false,
        guidance: None,
    };
    (db, journal, update)
}
pub(super) fn messages(db: &Database) -> Vec<String> {
    db.with_connection(|c| {
        let mut q = c.prepare("SELECT text FROM test_messages")?;
        Ok(q.query_map([], |r| r.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    })
    .unwrap()
}

struct ReportPermission;

impl guidance::Guide for ReportPermission {
    fn prepare(&self, _: &Update) -> Result<guidance::GuideInvocation> {
        panic!("Un informe solicitado no se clasifica")
    }
    fn permitted(&self, _: &Update) -> Result<bool> {
        Ok(false)
    }
    fn scheduled_report(&self, _: &Update) -> Result<bool> {
        Ok(true)
    }
}

pub(super) fn report_permission() -> guidance::GuideFactory {
    Arc::new(ReportPermission)
}

struct DeadlinePermission(Arc<std::sync::atomic::AtomicBool>);

impl guidance::Guide for DeadlinePermission {
    fn prepare(&self, _: &Update) -> Result<guidance::GuideInvocation> {
        panic!("Un vencimiento confirmado no se vuelve a clasificar")
    }
    fn permitted(&self, _: &Update) -> Result<bool> {
        panic!("El vencimiento tiene su propia autorización")
    }
    fn local_draft_permitted(&self, _: &SqliteConnection, _: &Update) -> Result<bool> {
        Ok(self.0.load(Ordering::SeqCst))
    }
    fn finish_local_draft(&self, c: &SqliteConnection, _: &Update, delivered: bool) -> Result<()> {
        c.execute(
            "INSERT INTO test_deadline_receipt(delivered) VALUES(?1)",
            [delivered],
        )?;
        Ok(())
    }
}

#[test]
fn local_notifications_deliver_only_the_complete_contextual_message() {
    for (kind, facts, line) in [
        (
            "tasks",
            json!({"event":"task_updates","pending":2,"without_visible_date":1,"examples":[{"subject":"Enviar el pedido"}]}),
            "En el tablero de pedidos veo que falta poner fecha al envío. Te conviene confirmar primero cuándo lo necesitan.",
        ),
        (
            "content",
            json!({"event":"urgent_message","reference":"Entrega"}),
            "En el tablero de pedidos hay una entrega que necesita tu atención.",
        ),
        (
            "operation",
            json!({"event":"monitored_action","action":"Archivar","receipt":"result_unconfirmed"}),
            "No pude confirmar el archivo en el tablero de pedidos.",
        ),
        (
            "content",
            json!({"event":"empty_field","field":"fecha de envío"}),
            "En el tablero de pedidos falta la fecha de envío.",
        ),
        (
            "content",
            json!({"event":"inactivity","fields":["estado"],"since":"29/10/2026 07:01:00"}),
            "El estado del pedido lleva sin cambios desde el 29 de octubre en el tablero de pedidos.",
        ),
        (
            "change",
            json!({"event":"changed_field","field":"destino"}),
            "Cambió el destino del pedido en el tablero de pedidos.",
        ),
        (
            "semantic",
            json!({"event":"relevant_observation","observation":{"body":"Quedó cerrado el acceso a la zona de carga"}}),
            "En el tablero de pedidos avisan que cerraron el acceso a la zona de carga.",
        ),
        (
            "operation",
            json!({"event":"effect_unconfirmed","paused":true}),
            "La revisión del tablero de pedidos quedó pausada hasta que podamos comprobar el efecto.",
        ),
    ] {
        for succeeds in [true, false] {
            let (db, journal, mut update) = fixture();
            if kind != "operation" {
                update.state = "succeeded".into();
                update.reference.state = update.state.clone();
            }
            update.event_key = format!("assignment-local:{kind}:7");
            update.code = "monitoring_local_draft".into();
            update.reference.novelty = Some(Novelty {
                kind: kind.into(),
                id: 7,
                asked: false,
            });
            update.observation = Some(
                json!({"source":"Tablero de pedidos","subject":null,"advance":false,"facts":facts})
                    .to_string(),
            );
            db.with_connection(|c| {
                c.execute_batch("CREATE TABLE test_deadline_receipt(delivered INTEGER)")?;
                Ok(())
            })
            .unwrap();
            Store(db.clone()).accept(&update).unwrap();
            let permission: guidance::GuideFactory = Arc::new(DeadlinePermission(Arc::new(
                std::sync::atomic::AtomicBool::new(true),
            )));
            let render =
                |_: &Settings, instructions: &str, input: &str, output| -> Result<String> {
                    assert_eq!(instructions, LOCAL_NOTICE_INSTRUCTIONS);
                    assert_eq!(output, crate::codex::ScopedOutput::Message);
                    assert_eq!(
                        serde_json::from_str::<serde_json::Value>(input)?["local_observation"],
                        facts
                    );
                    Ok(if succeeds {
                        json!({"message":line}).to_string()
                    } else {
                        "respuesta inválida".into()
                    })
                };
            assert!(
                step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission))
                    .unwrap()
            );
            if !succeeds
                && matches!(
                    facts["event"].as_str(),
                    Some("urgent_message" | "monitored_action" | "task_updates")
                )
            {
                let lines = messages(&db);
                assert_eq!(lines.len(), 1);
                assert!(lines[0].contains("Tablero de pedidos"));
                assert!(!lines[0].contains(" · ") && !lines[0].contains("result_unconfirmed"));
            } else {
                assert_eq!(
                    messages(&db),
                    succeeds.then_some(line).into_iter().collect::<Vec<_>>()
                );
            }
        }
    }
}

#[test]
fn deadline_drafts_from_the_source_and_checks_permission_again_before_delivery() {
    let message = "¿Todavía tienes que renovar el permiso? En tus Recordatorios de iCloud figura con vencimiento el 29 de octubre.";
    let previous = "En Recordatorios de iCloud, «Preparar la mochila» sigue pendiente con fecha del 28 de octubre. ¿Pudiste hacerlo?";
    let repeated = "En Recordatorios de iCloud, «Renovar el permiso» sigue pendiente con fecha del 29 de octubre. ¿Pudiste hacerlo?";
    for (response, revoked, combined) in [
        (Some(message), false, false),
        (Some(message), false, true),
        (Some(message), true, false),
        (None, false, false),
        (Some("¿Sigue pendiente esta tarea?"), false, false),
    ] {
        let (db, journal, mut update) = fixture();
        update.event_key = "assignment-local:deadline:7".into();
        update.code = "monitoring_deadline_draft".into();
        update.state = "succeeded".into();
        update.reference.state = update.state.clone();
        update.reference.novelty = Some(Novelty {
            kind: "deadline".into(),
            id: 7,
            asked: true,
        });
        let mut observation = json!({"source":"Recordatorios de iCloud","subject":"Renovar el permiso","date":"29/10/2026","advance":false});
        if combined {
            observation["facts"] = json!({"offer_help":true});
        }
        update.observation = Some(observation.to_string());
        db.with_connection(|c| {
            c.execute_batch("CREATE TABLE test_deadline_receipt(delivered INTEGER)")?;
            let mut notice = update.clone();
            for (id, state, text) in [
                (1, "delivered", previous),
                (2, "ready", "Aviso aún sin entregar"),
                (3, "delivered", "Aviso de una revisión anterior"),
                (4, "delivered", "Aviso de otro chat"),
                (5, "delivered", "Aviso de una época anterior del chat"),
            ] {
                notice.event_key = format!("assignment-local:deadline:{id}");
                notice.reference.novelty.as_mut().unwrap().id = id;
                notice.reference.policy_revision = if id == 3 { 1 } else { update.reference.policy_revision };
                notice.origin.conversation_id = if id == 4 { 99 } else { update.origin.conversation_id };
                notice.origin.epoch = if id == 5 { 99 } else { update.origin.epoch };
                c.execute(
                    "INSERT INTO llm_execution_notices(event_key,bot_id,document,state,rendered_text)
                     VALUES(?1,'gennie',?2,?3,?4)",
                    params![notice.event_key, serde_json::to_string(&notice)?, state, text],
                )?;
            }
            Ok(())
        })
        .unwrap();
        let store = Store(db.clone());
        assert_eq!(store.recent_notice_wording(&update).unwrap(), [previous]);
        db.with_connection(|c| {
            c.execute("DELETE FROM llm_execution_notices WHERE state='ready'", [])?;
            Ok(())
        })
        .unwrap();
        store.accept(&update).unwrap();
        let permitted = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let owner: guidance::GuideFactory = Arc::new(DeadlinePermission(permitted.clone()));
        let render = |_: &Settings, instructions: &str, input: &str, output| -> Result<String> {
            assert_eq!(instructions, DEADLINE_INSTRUCTIONS);
            assert_eq!(output, crate::codex::ScopedOutput::MessageAlternatives);
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(input)?,
                json!({"task":if combined { "follow_up_with_help" } else { "follow_up" },
                    "facts":{"source":"Recordatorios de iCloud","subject":"Renovar el permiso",
                    "deadline_local":"29/10/2026","advance":false},"recent_notice_wording":[previous]})
            );
            if revoked {
                permitted.store(false, Ordering::SeqCst);
            }
            let response = response.ok_or("No se pudo iniciar el turno")?;
            let primary = if response == message {
                repeated
            } else {
                response
            };
            Ok(json!({"message":primary,"alternative": response}).to_string())
        };
        assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&owner)).unwrap());
        assert!(!step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&owner)).unwrap());
        let sent = response == Some(message) && !revoked;
        assert_eq!(
            messages(&db),
            sent.then_some(message).into_iter().collect::<Vec<_>>()
        );
        db.with_connection(|c| {
            let delivered: bool =
                c.query_row("SELECT delivered FROM test_deadline_receipt", [], |r| {
                    r.get(0)
                })?;
            let (attempted, state): (bool, String) = c.query_row(
                "SELECT render_attempted_at IS NOT NULL,state FROM llm_execution_notices WHERE event_key=?1",
                [&update.event_key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert!(attempted);
            assert_eq!(delivered, sent);
            assert_eq!(state, if sent { "delivered" } else { "discarded" });
            Ok(())
        })
        .unwrap();
    }
}

#[test]
fn an_informational_deadline_has_a_factual_fallback_when_drafting_fails() {
    informational_deadline_case(
        None,
        "Te aviso con tiempo para que puedas organizarte. En Recordatorios de iCloud tienes «Renovar el permiso» para el 29/10/2026.",
    );
}

#[test]
fn first_informational_deadline_prefers_actionable_wording() {
    let helpful = "Para renovar el permiso, te conviene revisar qué documentos necesitas. En Recordatorios de iCloud lo tienes para el 29/10/2026.";
    informational_deadline_case(Some(helpful), helpful);
}

fn informational_deadline_case(alternative: Option<&str>, expected: &str) {
    let (db, journal, mut update) = fixture();
    update.event_key = "assignment-local:deadline:7".into();
    update.code = "monitoring_deadline_draft".into();
    update.state = "succeeded".into();
    update.reference.state = update.state.clone();
    update.reference.novelty = Some(Novelty {
        kind: "deadline".into(),
        id: 7,
        asked: false,
    });
    update.observation = Some(
        json!({"source":"Recordatorios de iCloud","subject":"Renovar el permiso",
        "date":"29/10/2026","advance":true})
        .to_string(),
    );
    db.with_connection(|c| {
        c.execute_batch("CREATE TABLE test_deadline_receipt(delivered INTEGER)")?;
        Ok(())
    })
    .unwrap();
    Store(db.clone()).accept(&update).unwrap();
    let permission: guidance::GuideFactory = Arc::new(DeadlinePermission(Arc::new(
        std::sync::atomic::AtomicBool::new(true),
    )));
    let render = |_: &Settings, _: &str, _: &str, output| -> Result<String> {
        let alternative = alternative.ok_or("Turno fallido")?;
        assert_eq!(output, crate::codex::ScopedOutput::MessageAlternatives);
        Ok(json!({"message":"El recordatorio «Renovar el permiso» en Recordatorios de iCloud vence el 29/10/2026.", "alternative": alternative}).to_string())
    };
    assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap());
    assert_eq!(messages(&db), [expected]);
}

struct EscalationPermission(bool, bool);

impl guidance::Guide for EscalationPermission {
    fn prepare(&self, _: &Update) -> Result<guidance::GuideInvocation> {
        panic!("El escalamiento ya tiene decisión del Guía")
    }
    fn permitted(&self, _: &Update) -> Result<bool> {
        panic!("El escalamiento comprueba su propia autorización")
    }
    fn escalation_permitted(&self, _: &SqliteConnection, _: &Update) -> Result<bool> {
        Ok(self.0)
    }
    fn reserve_escalation(&self, _: &SqliteConnection, _: &Update) -> Result<bool> {
        Ok(self.0 && self.1)
    }
}

fn escalation_fixture() -> (Database, Arc<Journal>, Update) {
    let (db, journal, mut update) = fixture();
    update.event_key = "assignment-escalation:4".into();
    update.code = "monitoring_escalated".into();
    update.state = "succeeded".into();
    update.reference.state = update.state.clone();
    update.reference.novelty = Some(Novelty {
        kind: "semantic".into(),
        id: 4,
        asked: false,
    });
    update.observation = Some(json!({"criterio":"Urgencia acordada","novedad":{"body":"CUARTO_MENSAJE","thread_excerpt":"HILO_DEL_CUARTO"}}).to_string());
    (db, journal, update)
}

#[test]
fn escalation_stays_in_activity_without_a_draft() {
    let (db, journal, update) = escalation_fixture();
    let store = Store(db.clone());
    store.accept(&update).unwrap();
    store.accept(&update).unwrap();
    let render = |_: &Settings, _: &str, _: &str, _| -> Result<String> {
        panic!("Sin una reserva no se abre otro turno")
    };
    let permission: guidance::GuideFactory = Arc::new(EscalationPermission(true, false));
    assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap());
    store.recover().unwrap();
    store.accept(&update).unwrap();
    assert!(
        !step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap()
    );
    assert!(messages(&db).is_empty());
    db.with_connection(|c| {
        let (state, payload, reserved): (String, Option<String>, bool) = c.query_row(
            "SELECT state,json_extract(document,'$.observation'),render_attempted_at IS NOT NULL FROM llm_execution_notices", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(state, "discarded");
        assert_eq!(payload, None);
        assert!(!reserved);
        Ok(())
    }).unwrap();
}

#[test]
fn a_legacy_review_without_explicit_report_authorization_never_reserves_a_model() {
    let (db, journal, update) = fixture();
    Store(db.clone()).accept(&update).unwrap();
    let render = |_: &Settings, _: &str, _: &str, _| -> Result<String> {
        panic!("La revisión debe quedar en Actividad")
    };
    assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, None).unwrap());
    let detail = decision_details(&db, update.reference.run_id)
        .unwrap()
        .unwrap();
    assert_eq!(detail["state"], "discarded");
    assert_eq!(detail["render_attempted"], false);
    assert!(messages(&db).is_empty());
}

#[test]
fn a_selected_escalation_with_budget_drafts_once_after_decisions() {
    let (db, journal, update) = escalation_fixture();
    let store = Store(db.clone());
    store.accept(&update).unwrap();
    let permission: guidance::GuideFactory = Arc::new(EscalationPermission(true, true));
    let calls = AtomicUsize::new(0);
    let render = |_: &Settings, instructions: &str, input: &str, output| {
        calls.fetch_add(1, Ordering::SeqCst);
        assert!(instructions.contains("Decisions ya aprobó"));
        assert_eq!(output, crate::codex::ScopedOutput::Message);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(input)?["action"],
            "escalate"
        );
        Ok(json!({"message":"Vi una novedad en la solicitud. Si quieres, puedo ayudarte a revisarla."}).to_string())
    };
    assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap());
    store.recover().unwrap();
    store.accept(&update).unwrap();
    assert!(
        !step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let messages = messages(&db);
    assert_eq!(messages.len(), 1);
    assert_eq!(
        messages[0],
        "Vi una novedad en la solicitud. Si quieres, puedo ayudarte a revisarla."
    );
}

#[test]
fn an_opportunity_summary_only_sends_the_complete_draft() {
    for llm_budget in [false, true] {
        let (db, journal, mut update) = escalation_fixture();
        update.observation = Some(
            json!({"fuente":"Recordatorios de iCloud","resumen":{"total":10,"oportunidades":[
                {"asunto":"Cambiar el bombillo","novedad":{"notes":"Detalle de prueba"}},
                {"asunto":"Planear las comidas"},
                {"asunto":"Comparar presupuestos"}
            ],"otros_asuntos":["Revisar el calendario","Preparar la instalación"]}})
            .to_string(),
        );
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        let permission: guidance::GuideFactory = Arc::new(EscalationPermission(true, llm_budget));
        let calls = AtomicUsize::new(0);
        let message = "En Recordatorios de iCloud vi que tienes pendiente planear las comidas y comparar presupuestos. ¿Cuánto quieres destinar a las compras de la semana?";
        let render = |_: &Settings, instructions: &str, input: &str, output| {
            calls.fetch_add(1, Ordering::SeqCst);
            assert!(instructions.contains("único mensaje breve"));
            assert!(input.contains("Cambiar el bombillo") && input.contains("Planear las comidas"));
            assert_eq!(output, crate::codex::ScopedOutput::Message);
            Ok(json!({"message":message}).to_string())
        };
        assert!(
            step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap()
        );
        store.recover().unwrap();
        store.accept(&update).unwrap();
        assert!(
            !step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap()
        );
        assert_eq!(calls.load(Ordering::SeqCst), usize::from(llm_budget));
        let expected = if llm_budget { vec![message] } else { vec![] };
        assert_eq!(messages(&db), expected);
    }
}

#[test]
fn an_individual_opportunity_sends_contextual_help_or_stays_in_activity() {
    for (budget, draft, expected) in [
        (false, None, Some((None, "no estuvo disponible"))),
        (
            true,
            Some("malformed"),
            Some((Some("render_failed"), "no cumplió el formato")),
        ),
        (
            true,
            Some(
                r#"{"message":"Puedo ayudarte a encontrar un servidor de estudio. ¿Qué materia te gustaría estudiar en grupo?"}"#,
            ),
            Some((Some("render_failed"), "omitió el nombre de la fuente")),
        ),
        (
            true,
            Some(
                r#"{"message":"Vi en tus recordatorios de iCloud que buscas un servidor de estudio. ¿Qué materia te gustaría estudiar en grupo?"}"#,
            ),
            None,
        ),
    ] {
        let (db, journal, mut update) = escalation_fixture();
        update.observation = Some(json!({"fuente":"Recordatorios de iCloud","asunto":"Buscar un servidor de estudio",
            "observacion":{"tipo":"appeared"},"novedad":{"title":"Buscar un servidor de estudio","notes":""},
            "vencimiento_local":{"fecha_local":"09/12/2026 a las 14:23","instante":1796844180}}).to_string());
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        let permission: guidance::GuideFactory = Arc::new(EscalationPermission(true, budget));
        let render = |_: &Settings, instructions: &str, input: &str, _| -> Result<String> {
            assert!(instructions.contains("pregunta por ese criterio"));
            assert!(input.contains("Buscar un servidor de estudio"));
            assert!(input.contains(r#""host_precedes_with_deadline":true"#));
            Ok(draft.expect("Sin presupuesto no hay turno").into())
        };
        assert!(
            step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap()
        );
        if let Some((code, reason)) = expected {
            assert!(messages(&db).is_empty());
            db.with_connection(|db| {
                let (state, failure, notice_reason): (String, Option<String>, String) = db
                    .query_row(
                        "SELECT state,failure_code,notice_reason FROM llm_execution_notices",
                        [],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                    )?;
                assert_eq!(state, "discarded");
                assert_eq!(failure.as_deref(), code);
                assert!(notice_reason.contains(reason));
                Ok(())
            })
            .unwrap();
        } else {
            let delivered = messages(&db);
            assert_eq!(delivered.len(), 1);
            assert!(delivered[0].starts_with("«Buscar un servidor de estudio»"));
            assert!(delivered[0].contains("09/12/2026 a las 14:23"));
            assert_eq!(
                delivered[0]
                    .to_lowercase()
                    .matches("recordatorios de icloud")
                    .count(),
                1
            );
            assert!(delivered[0].contains("¿Qué materia te gustaría estudiar en grupo?"));
        }
    }
}

#[test]
fn an_opportunity_states_the_local_time_and_how_close_it_is() {
    let due = json!({"fecha_local":"09/12/2026 a las 14:23","instante":360});
    assert_eq!(
        opportunity_deadline_line(&due, "Tomar curso de IA", Some(0)).as_deref(),
        Some("«Tomar curso de IA» vence dentro de poco, el 09/12/2026 a las 14:23.")
    );
    assert!(
        opportunity_deadline_line(&due, "Tomar curso de IA", Some(361))
            .unwrap()
            .contains("tenía plazo")
    );
    assert_eq!(
        opportunity_deadline_line(
            &json!({"fecha_local":"09/12/2026"}),
            "Tomar curso de IA",
            Some(0)
        )
        .as_deref(),
        Some("«Tomar curso de IA» está programado para el 09/12/2026.")
    );
}

#[test]
fn an_approved_deadline_outlives_a_failed_draft_only_in_its_original_chat() {
    for (pending_confirmed, origin_changed) in [(true, false), (true, true), (false, false)] {
        let (db, journal, mut update) = escalation_fixture();
        update.observation = Some(
            json!({
                "fuente":"Recordatorios de iCloud", "asunto":"Renovar el permiso",
                "observacion":{"tipo":"appeared"},
                "vencimiento_local":{"fecha_local":"29/10/2026"},
                "plazo_pendiente":pending_confirmed,
            })
            .to_string(),
        );
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        let owner: guidance::GuideFactory = Arc::new(EscalationPermission(true, true));
        let render = |_: &Settings, _: &str, _: &str, _| -> Result<String> {
            if origin_changed {
                journal.epoch.store(2, Ordering::SeqCst);
            }
            Err("Error privado del proveedor".into())
        };
        assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&owner)).unwrap());
        store.recover().unwrap();
        store.accept(&update).unwrap();
        assert!(!step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&owner)).unwrap());
        let receipt = escalation_receipts(&db, &[4, 5]).unwrap();
        assert_eq!(receipt.len(), 1);
        assert_eq!(receipt[&4]["render_attempted"], true);
        if origin_changed || !pending_confirmed {
            assert!(messages(&db).is_empty());
            assert_eq!(receipt[&4]["state"], "discarded");
        } else {
            assert_eq!(
                messages(&db),
                [
                    "Según Recordatorios de iCloud, «Renovar el permiso» está programado para el 29/10/2026."
                ]
            );
            assert_eq!(receipt[&4]["state"], "delivered");
            let reason = receipt[&4]["reason"].as_str().unwrap();
            assert!(reason.contains("plazo confirmado"));
            assert!(!reason.contains("Error privado"));
        }
    }
}

#[test]
fn unavailable_or_interrupted_escalation_never_replays_the_bot_turn() {
    let (db, journal, update) = escalation_fixture();
    let store = Store(db.clone());
    assert!(!store.accept_when(&update, |_| Ok(false)).unwrap());
    assert!(store.next().unwrap().is_none());
    store.accept(&update).unwrap();
    let render =
        |_: &Settings, _: &str, _: &str, _| -> Result<String> { panic!("No debe llamar al bot") };
    let denied: guidance::GuideFactory = Arc::new(EscalationPermission(false, true));
    assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&denied)).unwrap());
    let mut next = update;
    next.event_key = "assignment-escalation:5".into();
    next.reference.novelty.as_mut().unwrap().id = 5;
    store.accept(&next).unwrap();
    let (reserved, ready) = store.next().unwrap().unwrap();
    assert!(!ready);
    store
        .reserve(
            &reserved,
            &employees::load(&db, employees::Role::Bot).unwrap(),
        )
        .unwrap();
    store.recover().unwrap();
    store.accept(&next).unwrap();
    let allowed: guidance::GuideFactory = Arc::new(EscalationPermission(true, true));
    assert!(!step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&allowed)).unwrap());
    assert!(messages(&db).is_empty());
}

#[test]
fn typed_input_is_idempotent_and_bot_renders_once_without_a_helper_identity() {
    let (db, journal, update) = fixture();
    let store = Store(db.clone());
    store.accept(&update).unwrap();
    store.accept(&update).unwrap();
    let mut different = update.clone();
    different.origin.conversation_id = 8;
    assert!(store.accept(&different).is_err());
    let calls = AtomicUsize::new(0);
    let render = |_: &Settings, instructions: &str, input: &str| -> Result<String> {
        calls.fetch_add(1, Ordering::SeqCst);
        assert!(instructions.contains("No tienes herramientas"));
        let input: serde_json::Value = serde_json::from_str(input)?;
        assert_eq!(input["host_state"], "uncertain");
        assert_eq!(
            input["origin_context"][0]["text"],
            "Solo la sesión de origen"
        );
        assert!(input.get("helper_observation").is_none());
        Ok(json!({"message":"La función no confirmó el resultado; quedó pausada para comprobarlo."}).to_string())
    };
    assert!(step(&db, journal.as_ref(), &render).unwrap());
    assert!(!step(&db, journal.as_ref(), &render).unwrap());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(messages(&db).len(), 1);
    assert_eq!(journal.commits.load(Ordering::SeqCst), 1);
    db.with_connection(|c| {
        assert_eq!(
            c.query_row("SELECT count(*) FROM llm_delegations", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        let config: String =
            c.query_row("SELECT render_config FROM llm_execution_notices", [], |r| {
                r.get(0)
            })?;
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&config)?["capabilities"],
            json!([])
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn ordinary_notice_uses_message_contract_on_the_real_transport() {
    let (db, journal, update) = fixture();
    let store = Store(db.clone());
    store.accept(&update).unwrap();
    let calls = AtomicUsize::new(0);
    let render = |_: &Settings, instructions: &str, input: &str, output| {
        calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(instructions, INSTRUCTIONS);
        assert_eq!(output, crate::codex::ScopedOutput::Message);
        crate::codex::scoped_output_tests::render(input, output)
    };
    let permission = report_permission();
    assert!(step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap());
    assert!(
        !step_with_guide(&db, journal.as_ref(), &render, &|| false, Some(&permission)).unwrap()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(messages(&db), vec!["Mensaje exclusivo de Gennie"]);
}
#[test]
fn failed_delivery_rolls_back_message_and_reuses_ready_text_without_more_inference() {
    let (db, journal, update) = fixture();
    Store(db.clone()).accept(&update).unwrap();
    db.with_connection(|c|{c.execute_batch("CREATE TRIGGER reject_notice_receipt BEFORE UPDATE ON llm_execution_notices WHEN NEW.state='delivered' BEGIN SELECT RAISE(ABORT,'fixture'); END;")?;Ok(())}).unwrap();
    let calls = AtomicUsize::new(0);
    let render = |_: &Settings, _: &str, _: &str| -> Result<String> {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(json!({"message":"Comprueba el efecto antes de continuar."}).to_string())
    };
    assert!(step(&db, journal.as_ref(), &render).is_err());
    assert!(messages(&db).is_empty());
    db.with_connection(|c| {
        c.execute_batch("DROP TRIGGER reject_notice_receipt")?;
        Ok(())
    })
    .unwrap();
    Store(db.clone()).recover().unwrap();
    assert!(step(&db, journal.as_ref(), &render).unwrap());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(messages(&db).len(), 1);
}
#[test]
fn interrupted_or_invalid_render_does_not_send_a_fallback() {
    for interrupted in [false, true] {
        let (db, journal, update) = fixture();
        let store = Store(db.clone());
        store.accept(&update).unwrap();
        if interrupted {
            store.next().unwrap();
            store.recover().unwrap();
        }
        let calls = AtomicUsize::new(0);
        let render = |_: &Settings, _: &str, _: &str| -> Result<String> {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok("malformed".into())
        };
        step(&db, journal.as_ref(), &render).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), usize::from(!interrupted));
        assert!(messages(&db).is_empty());
        assert!(!step(&db, journal.as_ref(), &render).unwrap());
    }
}
#[test]
fn closed_bot_ingress_rejects_new_notices_without_inference() {
    let (db, journal, update) = fixture();
    let (events, _) = std::sync::mpsc::channel();
    let mut worker =
        crate::delegation::Worker::start(db.clone(), Some(journal), events, None).unwrap();
    let receiver = worker.receiver.clone();
    worker.stop().unwrap();
    assert!(receiver.accept_execution_notice(&update).is_err());
    assert!(Store(db).next().unwrap().is_none());
}
#[test]
fn invalid_origin_is_discarded_before_render_and_inconsistent_facts_are_rejected() {
    let (db, journal, update) = fixture();
    let store = Store(db.clone());
    let mut invalid = update.clone();
    invalid.reference.state = "succeeded".into();
    assert!(store.accept(&invalid).is_err());
    store.accept(&update).unwrap();
    journal.epoch.store(2, Ordering::SeqCst);
    assert!(
        step(&db, journal.as_ref(), &|_, _, _| panic!(
            "no inference for deleted origin"
        ))
        .unwrap()
    );
    assert!(messages(&db).is_empty());
    assert!(!step(&db, journal.as_ref(), &|_, _, _| panic!("no retry")).unwrap());
}

#[test]
fn shutdown_records_interrupted_render_without_a_second_model_call() {
    let (db, journal, update) = fixture();
    let store = Store(db.clone());
    store.accept(&update).unwrap();
    let closing = std::sync::atomic::AtomicBool::new(false);
    let calls = AtomicUsize::new(0);
    let render = |_: &Settings, _: &str, _: &str| -> Result<String> {
        calls.fetch_add(1, Ordering::SeqCst);
        closing.store(true, Ordering::SeqCst);
        Err("cancelled fixture".into())
    };
    assert!(
        step_with_shutdown(&db, journal.as_ref(), &render, &|| closing
            .load(Ordering::SeqCst))
        .unwrap()
    );
    assert!(messages(&db).is_empty());
    db.with_connection(|c| {
        assert_eq!(
            c.query_row("SELECT failure_code FROM llm_execution_notices", [], |r| {
                r.get::<_, String>(0)
            })?,
            "interrupted"
        );
        Ok(())
    })
    .unwrap();
    store.recover().unwrap();
    assert!(
        step(&db, journal.as_ref(), &|_, _, _| panic!(
            "no automatic second inference"
        ))
        .unwrap()
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(messages(&db).is_empty());
}

#[test]
fn scheduled_report_delivers_ten_summaries_instead_of_a_status_acknowledgement() {
    let (db, journal, mut update) = fixture();
    update.state = "succeeded".into();
    update.reference.state = "succeeded".into();
    update.code = "outcome_recorded".into();
    update.observation = Some(format!("{} registro-10", "dato ".repeat(11000)));
    let report = (1..=10)
        .map(|id| format!("{id}. Remitente y fecha: {}", "resumen ".repeat(30)))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned();
    Store(db.clone()).accept(&update).unwrap();
    let render = |_: &Settings, _: &str, input: &str| -> Result<String> {
        assert!(input.contains("registro-10"));
        Ok(json!({"message":report}).to_string())
    };
    assert!(step(&db, journal.as_ref(), &render).unwrap());
    assert_eq!(messages(&db), vec![report.clone()]);
    assert!(!step(&db, journal.as_ref(), &render).unwrap());
}

#[test]
fn report_bounds_still_reject_unbounded_observations_and_messages() {
    let (_, _, mut update) = fixture();
    update.observation = Some("x".repeat(128 * 1024 + 1));
    assert!(update.validate().is_err());
    let report = json!({"message":"x".repeat(6001)}).to_string();
    assert!(delegation::validate_rendered_with_limit(&report, 6000).is_err());
    assert!(
        delegation::validate_rendered(&json!({"message":"x".repeat(1201)}).to_string()).is_err()
    );
}
#[test]
fn summary_prioritizes_the_closest_time_without_inventing_hours() {
    let mut payload = json!({"resumen":{"oportunidades":[
        {"asunto":"Buscar camping"},
        {"asunto":"Leer", "vencimiento_local":{"fecha_local":"09/12/2026"}},
        {"asunto":"Salir a caminar", "vencimiento_local":{"instante":2020}},
        {"asunto":"Enviar informe", "vencimiento_local":{"instante":3400}}
    ]}});
    prepare_opportunity_summary(&mut payload, 1000);
    let items = payload["resumen"]["oportunidades"].as_array().unwrap();
    assert_eq!(items[0]["asunto"], "Salir a caminar");
    assert_eq!(items[0]["minutos_hasta_la_hora"], 17);
    assert_eq!(items[1]["asunto"], "Enviar informe");
    assert!(items[3].get("minutos_hasta_la_hora").is_none());
}

#[test]
fn monitoring_report_is_written_by_the_assistant() {
    let (db, journal, mut update) = fixture();
    update.state = "succeeded".into();
    update.reference.state = update.state.clone();
    update.code = "monitoring_report".into();
    update.observation=Some(json!({"fuente":"Correo","lecturas_confirmadas":3,"lecturas_incompletas":2,"resultados":{},"extra":"PRIVATE_FIELD"}).to_string());
    Store(db.clone()).accept(&update).unwrap();
    let answer = "Pude revisar tu correo tres veces. Otras dos revisiones quedaron incompletas, así que podría faltar algo.";
    step(&db, journal.as_ref(), &|_, _, input| {
        assert!(input.contains("Correo") && !input.contains("PRIVATE_FIELD"));
        Ok(json!({"message":answer}).to_string())
    })
    .unwrap();
    assert_eq!(messages(&db), vec![answer]);
}

#[test]
fn monitoring_report_rejects_internal_summary_without_silencing_the_notice() {
    let (db, journal, mut update) = fixture();
    update.state = "succeeded".into();
    update.reference.state = update.state.clone();
    update.code = "monitoring_report".into();
    update.observation=Some(json!({"fuente":"Correo","lecturas_confirmadas":3,"lecturas_incompletas":2,"resultados":{}}).to_string());
    Store(db.clone()).accept(&update).unwrap();
    step(&db, journal.as_ref(), &|_, _, _| {
        Ok(json!({"message":"Informe de Correo · 3 revisiones confirmadas"}).to_string())
    })
    .unwrap();
    let texts = messages(&db);
    assert_eq!(texts.len(), 1);
    assert!(texts[0].contains("resumen completo") && !texts[0].contains(" · "));
}
