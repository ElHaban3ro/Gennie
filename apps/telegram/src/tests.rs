use super::*;
use api::{Destination, Update};
use serde_json::json;
use std::cell::{Cell, RefCell};

const BOT: i64 = 80000000001;
const ALICE: i64 = 90000000001;
const BOB: i64 = 90000000002;

#[test]
fn reply_to_a_reminder_retains_the_exact_message() {
    let db = Database::memory().unwrap();
    let store = setup(db.clone());
    store
        .ingest(BOT, &[update(1, ALICE, None, "/start")])
        .unwrap();
    store.access(BOT, ALICE, Access::Approved).unwrap();
    db.with_connection(|c| {
        c.execute("INSERT INTO telegram_updates(bot_id,update_id,user_id,chat_id,topic_id,output_message_id,source_message_id,state)
                VALUES(?1,-1,?2,?2,9,1000,62,'sent'),(?1,-2,?2,?2,9,1001,63,'uncertain')",
            gennie_db::params![BOT, ALICE])?;
        Ok(())
    }).unwrap();
    store
        .ingest(BOT, &[update(2, ALICE, Some(9), "/new")])
        .unwrap();
    let reset = store.claim(BOT, false).unwrap().unwrap();
    store
        .ready(reset.id, "Nueva conversación", false, true)
        .unwrap();
    let sent = store.claim(BOT, true).unwrap().unwrap();
    store.sent(sent.id, 1020).unwrap();
    for (id, topic, parent, expected) in [
        (3, 9, 1000, Some(62)),
        (4, 10, 1000, None),
        (5, 9, 1001, None),
    ] {
        let reply = serde_json::from_value(json!({
            "update_id": id,
            "message": {
                "message_id": 1100 + id, "message_thread_id": topic,
                "chat": {"id": ALICE, "type": "private"},
                "from": {"id": ALICE, "is_bot": false, "first_name": "Alice"},
                "text": "Sí, ya lo hice",
                "reply_to_message": {"message_id": parent}
            }
        }))
        .unwrap();
        store.ingest(BOT, &[reply]).unwrap();
        let job = store.claim(BOT, false).unwrap().unwrap();
        let request = store.channel_request(BOT, &job).unwrap();
        assert_eq!(request.text, "Sí, ya lo hice");
        assert_eq!(request.reply_to, expected);
        if expected.is_some() {
            assert!(request.channel_key.ends_with(&format!(":9:{}", reset.id)));
        }
        store.ready(job.id, "Recibido", false, false).unwrap();
        let sent = store.claim(BOT, true).unwrap().unwrap();
        store.sent(sent.id, 1200 + id).unwrap();
    }
}

#[test]
fn the_first_reply_after_a_delivered_notice_keeps_its_reference_across_new() {
    let store = setup(Database::memory().unwrap());
    approve(&store);
    store
        .ingest(BOT, &[update(3, ALICE, None, "/new")])
        .unwrap();
    let reset = store.claim(BOT, false).unwrap().unwrap();
    store
        .ready(reset.id, "Nueva conversación", false, true)
        .unwrap();
    let sent = store.claim(BOT, true).unwrap().unwrap();
    store.sent(sent.id, 1004).unwrap();
    store.0.with_connection(|c| {
        c.execute("INSERT INTO telegram_updates(bot_id,update_id,user_id,chat_id,topic_id,output_message_id,source_message_id,state)
            VALUES(?1,-1,?2,?2,0,1005,62,'sent'),(?1,-2,?2,?2,9,1006,63,'sent')",
            gennie_db::params![BOT,ALICE])?;
        Ok(())
    }).unwrap();
    for (id, expected) in [(7, Some(62)), (8, None)] {
        store
            .ingest(BOT, &[update(id, ALICE, None, "Sí, ya lo hice")])
            .unwrap();
        let job = store.claim(BOT, false).unwrap().unwrap();
        let request = store.channel_request(BOT, &job).unwrap();
        assert_eq!(request.recent_notice, expected);
        assert_eq!(request.reply_to, None);
        assert!(request.channel_key.ends_with(&format!(":0:{}", reset.id)));
        store
            .0
            .with_connection(|c| {
                c.execute(
                    "UPDATE telegram_updates SET state='processed' WHERE id=?1",
                    [job.id],
                )?;
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn concise_upgrade_revalidates_backlog_without_sending_progress_or_replaying_uncertainty() {
    let db = Database::memory().unwrap();
    let module = Telegram::new(None, |_, _, _, _| unreachable!());
    db.migrate("telegram", &module.migrations()[..3]).unwrap();
    let store = Store(db.clone());
    store
        .ingest(
            BOT,
            &[
                update(1, ALICE, None, "/start"),
                update(2, BOB, None, "/start"),
            ],
        )
        .unwrap();
    for user in [ALICE, BOB] {
        store.access(BOT, user, Access::Approved).unwrap();
    }
    let key = format!("telegram:{BOT}:{ALICE}:{ALICE}:9:0");
    db.with_connection(|c| {
        c.execute("INSERT INTO telegram_channel_routes(channel_key,bot_id,user_id,chat_id,topic_id,reply_to_message_id,last_source_id) VALUES(?1,?2,?3,?3,9,1050,9000)",gennie_db::params![key,BOT,ALICE])?;
        for (update,id,text,state) in [(-1,1000,"Avance que no debe llegar","ready"),(-2,1001,"Resultado final","ready"),(-3,1002,"Entrega incierta","uncertain")] {
            c.execute("INSERT INTO telegram_updates(bot_id,update_id,user_id,chat_id,topic_id,reply_to_message_id,reply,state,source_message_id,source_part) VALUES(?1,?2,?3,?3,9,1050,?4,?5,?6,0)",gennie_db::params![BOT,update,ALICE,text,state,id])?;
        }Ok(())
    }).unwrap();
    db.migrate("telegram", module.migrations()).unwrap();
    assert!(store.claim(BOT, true).unwrap().is_none());
    let source = channels::Integration {
        synthesize: None,
        live: None,
        media_root: None,
        transcribe: None,
        reply: Arc::new(|_, _| unreachable!()),
        notices: Arc::new(move |k, after| {
            assert_eq!(k, key);
            assert!(after <= 1001);
            Ok(if after < 1001 {
                vec![channels::Notice {
                    id: 1001,
                    text: "Resultado final".into(),
                    is_response: false,
                    spoken: None,
                    created_at: String::new(),
                }]
            } else {
                vec![]
            })
        }),
    };
    store.forward_notices(BOT, &source).unwrap();
    store.forward_notices(BOT, &source).unwrap();
    let api = FakeTelegram::default();
    drain(&api, &store, &bot(), &|_, _, _, _| unreachable!());
    assert_eq!(api.sent.borrow().len(), 1);
    assert_eq!(api.sent.borrow()[0].1, "Resultado final");
    assert_eq!(store.uncertain(BOT).unwrap(), 1);
}

#[test]
fn upgrade_preserves_uncertain_deliveries_and_does_not_replay_inline_answers() {
    let db = Database::memory().unwrap();
    let module = Telegram::new(None, |_, _, _, _| unreachable!());
    db.migrate("telegram", &module.migrations()[..2]).unwrap();
    let store = Store(db.clone());
    store
        .ingest(
            BOT,
            &[
                update(1, ALICE, None, "/start"),
                update(2, BOB, None, "/start"),
            ],
        )
        .unwrap();
    for user in [ALICE, BOB] {
        store.access(BOT, user, Access::Approved).unwrap();
    }
    store
        .ingest(BOT, &[update(50, ALICE, Some(9), "Consulta anterior")])
        .unwrap();
    let id: i64 = db
        .with_connection(|c| {
            let id = c.query_row(
                "SELECT id FROM telegram_updates WHERE update_id=50",
                [],
                |r| r.get(0),
            )?;
            c.execute(
                "UPDATE telegram_updates SET state='processing' WHERE id=?1",
                [id],
            )?;
            Ok(id)
        })
        .unwrap();
    let job = store::Job {
        id,
        user_id: ALICE,
        chat_id: ALICE,
        topic_id: 9,
        message_id: 1050,
        text: "Consulta anterior".into(),
        profile_id: None,
        formatted_reply: None,
        audio_input: None,
        media_input: None,
        attachment_id: None,
        voice_reply: false,
    };
    let request = store.channel_request(BOT, &job).unwrap();
    // Fixture del escritor antiguo: todavía no existe formatted_reply.
    db.with_connection(|c| {
        c.execute("UPDATE telegram_updates SET state='ready',reply='Ya está registrado',remember=1 WHERE id=?1", [job.id])?;
        Ok(())
    }).unwrap();
    db.with_connection(|c| {
        c.execute(
            "UPDATE telegram_updates SET state='sending' WHERE id=?1",
            [job.id],
        )?;
        Ok(())
    })
    .unwrap();
    store.failed(job.id, true).unwrap();
    db.with_connection(|c| {
        c.execute("INSERT INTO telegram_updates(bot_id,update_id,user_id,chat_id,topic_id,reply_to_message_id,reply,state) VALUES(?1,-1600,?2,?2,9,1050,'Aviso previo','uncertain')",gennie_db::params![BOT,ALICE])?;Ok(())
    }).unwrap();
    db.migrate("telegram", module.migrations()).unwrap();
    let timestamp: String = db
        .with_connection(|c| {
            Ok(c.query_row(
                "SELECT created_at FROM telegram_updates WHERE id=?1",
                [job.id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    let key = request.channel_key;
    let source = channels::Integration {
        synthesize: None,
        live: None,
        media_root: None,
        transcribe: None,
        reply: Arc::new(|_, _| unreachable!()),
        notices: Arc::new(move |k, after| {
            assert_eq!(k, key);
            Ok([
                channels::Notice {
                    id: 99,
                    text: "Ya está registrado".into(),
                    is_response: true,
                    spoken: None,
                    created_at: timestamp.clone(),
                },
                channels::Notice {
                    id: 100,
                    text: "Aviso previo".into(),
                    is_response: false,
                    spoken: None,
                    created_at: timestamp.clone(),
                },
            ]
            .into_iter()
            .filter(|n| n.id > after)
            .collect())
        }),
    };
    store.forward_notices(BOT, &source).unwrap();
    store.forward_notices(BOT, &source).unwrap();
    assert!(store.claim(BOT, true).unwrap().is_none());
    assert_eq!(store.uncertain(BOT).unwrap(), 2);
    let source_id: i64 = db
        .with_connection(|c| {
            Ok(c.query_row(
                "SELECT source_message_id FROM telegram_updates WHERE update_id=-1600",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(source_id, 100);
}

#[test]
fn shutdown_cancels_and_joins_the_in_flight_channel() {
    struct Stopping {
        started: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
    }
    impl Transport for Stopping {
        fn identity(&self) -> std::result::Result<Bot, Error> {
            Ok(bot())
        }
        fn updates(&self, _: Option<i64>) -> std::result::Result<Vec<Update>, Error> {
            if self.started.load(Ordering::Acquire) {
                self.stop.store(true, Ordering::Release);
            }
            std::thread::sleep(Duration::from_millis(2));
            Ok(vec![])
        }
        fn send(
            &self,
            _: &Destination,
            _: &str,
            _: &[formatting::Entity],
        ) -> std::result::Result<i64, Error> {
            unreachable!()
        }
        fn create_topic(&self, _: i64, _: &str) -> std::result::Result<i64, Error> {
            unreachable!()
        }
    }
    let store = setup(Database::memory().unwrap());
    approve(&store);
    store
        .ingest(BOT, &[update(90, ALICE, None, "Prepara el informe")])
        .unwrap();
    let started = Arc::new(AtomicBool::new(false));
    let entered = started.clone();
    let joined = Arc::new(AtomicBool::new(false));
    let completed = joined.clone();
    let module = Telegram::new(None, |_, _, _, _| unreachable!()).with_integration(
        move |_, stopping| {
            entered.store(true, Ordering::Release);
            while !stopping.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(2));
            }
            completed.store(true, Ordering::Release);
            Err("Cancelado".into())
        },
        |_, _| Ok(vec![]),
    );
    let stop = Arc::new(AtomicBool::new(false));
    let api = Stopping {
        started,
        stop: stop.clone(),
    };
    let (_wake, signal) = mpsc::channel();
    work_integrated(
        &api,
        &store,
        &Shared::default(),
        &stop,
        &signal,
        module.respond.as_ref(),
        module.integration.as_ref(),
    )
    .unwrap();
    assert!(
        joined.load(Ordering::Acquire),
        "No dejar generación detached tras cerrar"
    );
    store.recover(BOT).unwrap();
    assert!(store.claim(BOT, false).unwrap().is_none());
}

#[test]
fn confirmed_reply_reaches_telegram_while_generation_is_still_running() {
    const INTERMEDIATE: &str = "Claro, voy a intentarlo de nuevo.";
    const FINAL: &str = "Terminé de revisar la captura.";

    struct Delivery {
        api: FakeTelegram,
        stop: Arc<AtomicBool>,
        completed: Arc<AtomicBool>,
        early: Cell<bool>,
        release: mpsc::Sender<()>,
        db: Database,
        deadline: std::time::Instant,
    }
    impl Transport for Delivery {
        fn identity(&self) -> std::result::Result<Bot, Error> {
            Ok(bot())
        }
        fn updates(&self, _: Option<i64>) -> std::result::Result<Vec<Update>, Error> {
            let state: String = self
                .db
                .with_connection(|c| {
                    Ok(c.query_row(
                        "SELECT state FROM telegram_updates WHERE update_id=100",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .unwrap();
            if (state == "processed"
                && self.api.sent.borrow().iter().any(|(_, text)| text == FINAL))
                || std::time::Instant::now() >= self.deadline
            {
                self.stop.store(true, Ordering::Release);
            }
            std::thread::sleep(Duration::from_millis(2));
            Ok(vec![])
        }
        fn send(
            &self,
            d: &Destination,
            t: &str,
            entities: &[formatting::Entity],
        ) -> std::result::Result<i64, Error> {
            if t == INTERMEDIATE {
                self.early.set(!self.completed.load(Ordering::Acquire));
                let _ = self.release.send(());
            }
            self.api.send(d, t, entities)
        }
        fn create_topic(&self, c: i64, n: &str) -> std::result::Result<i64, Error> {
            self.api.create_topic(c, n)
        }
    }
    let store = setup(Database::memory().unwrap());
    approve(&store);
    store
        .ingest(
            BOT,
            &[update(100, ALICE, Some(9), "Intenta sacar la captura")],
        )
        .unwrap();
    let completed = Arc::new(AtomicBool::new(false));
    let finished = completed.clone();
    let presence = gennie_presence::PresenceModule::default();
    store.0.migrate("presence", presence.migrations()).unwrap();
    let journal = presence.conversation_journal(store.0.clone());
    let source = store.0.clone();
    let journal_db = store.0.clone();
    let (release, wait) = mpsc::channel();
    let wait = Mutex::new(wait);
    let module = Telegram::new(None, |_, _, _, _| panic!("No usar texto aislado"))
        .with_integration(
            move |request, _| {
                const THREAD: &str = "telegram-test-thread";
                const TURN: &str = "telegram-test-turn";
                journal_db.with_connection(|c| {
                    journal.activate_channel(c, &request.channel_key, THREAD)
                })?;
                journal.prepare_user("codex", THREAD, &request.text, None)?;
                journal.begin_turn("codex", THREAD, TURN)?;
                journal.append_response("codex", THREAD, TURN, Some("first"), INTERMEDIATE)?;
                let _ = wait
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_millis(500));
                finished.store(true, Ordering::Release);
                journal.append_response("codex", THREAD, TURN, Some("last"), FINAL)?;
                journal.finish_turn_with_result("codex", THREAD, TURN, true)?;
                Ok(format!("{INTERMEDIATE}\n\n{FINAL}"))
            },
            move |key, after| {
                Ok(gennie_presence::channels::notices(&source, key, after)?
                    .into_iter()
                    .map(|n| channels::Notice {
                        id: n.id,
                        text: n.text,
                        is_response: n.is_response,
                        spoken: None,
                        created_at: n.created_at,
                    })
                    .collect())
            },
        );
    let stop = Arc::new(AtomicBool::new(false));
    let api = Delivery {
        api: FakeTelegram::default(),
        stop: stop.clone(),
        completed,
        early: Cell::new(false),
        release,
        db: store.0.clone(),
        deadline: std::time::Instant::now() + Duration::from_secs(3),
    };
    let (_wake, signal) = mpsc::channel();
    work_integrated(
        &api,
        &store,
        &Shared::default(),
        &stop,
        &signal,
        module.respond.as_ref(),
        module.integration.as_ref(),
    )
    .unwrap();
    assert!(
        api.early.get(),
        "La respuesta confirmada quedó retenida hasta que terminó la generación"
    );
    let sent = api.api.sent.borrow();
    assert_eq!(
        sent.iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>(),
        [INTERMEDIATE, FINAL]
    );
    assert!(sent.iter().all(|(dest, _)| dest.chat_id == ALICE
        && dest.message_thread_id == Some(9)
        && dest.reply_parameters.message_id == 1100));
    store
        .0
        .with_connection(|c| {
            let processed: bool = c.query_row(
                "SELECT state='processed' FROM telegram_updates WHERE update_id=100",
                [],
                |r| r.get(0),
            )?;
            let receipts: i64 = c.query_row(
                "SELECT count(*) FROM telegram_updates WHERE source_message_id IS NOT NULL
             AND state='sent' AND output_message_id IS NOT NULL",
                [],
                |r| r.get(0),
            )?;
            assert!(processed);
            assert_eq!(receipts, 2);
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_confirmed_deadline_notice_reaches_its_telegram_topic_once() {
    let store = setup(Database::memory().unwrap());
    approve(&store);
    let presence = gennie_presence::PresenceModule::default();
    store.0.migrate("presence", presence.migrations()).unwrap();
    let journal = presence.conversation_journal(store.0.clone());
    let thread = "deadline-test-thread";
    store
        .ingest(BOT, &[update(10, ALICE, Some(9), "Revisa el vencimiento")])
        .unwrap();
    let job = store.claim(BOT, false).unwrap().unwrap();
    let request = store.channel_request(BOT, &job).unwrap();
    store
        .0
        .with_connection(|c| journal.activate_channel(c, &request.channel_key, thread))
        .unwrap();
    let conversation = gennie_presence::history::conversation_for_thread(&store.0, thread).unwrap();
    let origin = gennie_presence::delegation::origin(&store.0, conversation)
        .unwrap()
        .unwrap();
    let notice = gennie_llm::notices::Update {
        template: None,
        guidance: None,
        event_key: "assignment-escalation:4".into(),
        origin,
        reference: gennie_llm::notices::Reference {
            novelty: Some(gennie_llm::notices::Novelty {
                kind: "semantic".into(),
                id: 4,
                asked: false,
            }),
            assignment_id: 3,
            instance_id: "a".repeat(32),
            policy_id: "deadline-test".into(),
            policy_revision: 1,
            run_id: 12,
            state: "succeeded".into(),
        },
        title: "Recordatorios de prueba".into(),
        scheduled_at: "2026-10-29T13:00:00Z".into(),
        state: "succeeded".into(),
        code: "monitoring_escalated".into(),
        observation: None,
        observation_truncated: false,
    };
    let message =
        "Según Recordatorios de prueba, «Renovar el permiso» tenía plazo hasta el 29/10/2026.";
    store
        .0
        .with_connection(|c| {
            let tx = c.transaction()?;
            assert!(journal.deliver_execution_notice(&tx, &notice, message)?);
            tx.commit()?;
            Ok(())
        })
        .unwrap();
    let db = store.0.clone();
    let telegram = Telegram::new(None, |_, _, _, _| unreachable!()).with_integration(
        |_, _| unreachable!(),
        move |key, after| {
            Ok(gennie_presence::channels::notices(&db, key, after)?
                .into_iter()
                .map(|notice| channels::Notice {
                    id: notice.id,
                    text: notice.text,
                    is_response: notice.is_response,
                    spoken: notice.spoken,
                    created_at: notice.created_at,
                })
                .collect())
        },
    );
    let api = FakeTelegram::default();
    for _ in 0..2 {
        store
            .forward_notices(BOT, telegram.integration.as_ref().unwrap())
            .unwrap();
        drain(&api, &store, &bot(), &|_, _, _, _| unreachable!());
    }
    let sent = api.sent.borrow();
    assert_eq!(sent.len(), 1);
    let (destination, text) = &sent[0];
    assert_eq!(destination.chat_id, ALICE);
    assert_eq!(destination.message_thread_id, Some(9));
    assert_eq!(destination.reply_parameters.message_id, 0);
    assert_eq!(text, message);
}

#[test]
fn integrated_channel_dispatches_literal_requests_and_routes_durable_reports() {
    let store = setup(Database::memory().unwrap());
    approve(&store);
    let mut requests = Vec::new();
    for (id, user, topic, text) in [
        (10, ALICE, Some(9), "  Revisa LinkedIn a las 08:00\n"),
        (11, BOB, Some(9), "Resume Gmail"),
        (12, ALICE, Some(10), "Pausa el informe"),
    ] {
        store.ingest(BOT, &[update(id, user, topic, text)]).unwrap();
        let job = store.claim(BOT, false).unwrap().unwrap();
        requests.push(store.channel_request(BOT, &job).unwrap());
        store
            .0
            .with_connection(|c| {
                c.execute(
                    "UPDATE telegram_updates SET state='processed' WHERE id=?1",
                    [job.id],
                )?;
                Ok(())
            })
            .unwrap();
    }
    assert_eq!(requests[0].text, "  Revisa LinkedIn a las 08:00\n");
    assert_ne!(requests[0].channel_key, requests[1].channel_key);
    assert_ne!(requests[0].channel_key, requests[2].channel_key);
    let alice = requests[0].channel_key.clone();
    let report = "🙂".repeat(6000);
    let source = channels::Integration {
        synthesize: None,
        live: None,
        media_root: None,
        transcribe: None,
        reply: Arc::new(|_, _| unreachable!()),
        notices: Arc::new(move |key, after| {
            Ok(if key == alice && after < 901 {
                vec![channels::Notice {
                    id: 901,
                    text: report.clone(),
                    is_response: false,
                    spoken: None,
                    created_at: String::new(),
                }]
            } else {
                vec![]
            })
        }),
    };
    store.forward_notices(BOT, &source).unwrap();
    store.forward_notices(BOT, &source).unwrap();
    let api = FakeTelegram::default();
    drain(&api, &store, &bot(), &|_, _, _, _| unreachable!());
    let sent = api.sent.borrow();
    assert_eq!(sent.len(), 3);
    assert!(sent.iter().all(|(d, t)| d.chat_id == ALICE
        && d.message_thread_id == Some(9)
        && d.reply_parameters.message_id == 0
        && t.encode_utf16().count() <= 4000));
    assert_eq!(
        serde_json::to_value(&sent[0].0).unwrap(),
        json!({"chat_id":ALICE,"message_thread_id":9})
    );
    assert_eq!(
        sent.iter().map(|(_, t)| t.as_str()).collect::<String>(),
        "🙂".repeat(6000)
    );
    drop(sent);
    store.access(BOT, ALICE, Access::Blocked).unwrap();
    let checked = channels::Integration {
        synthesize: None,
        live: None,
        media_root: None,
        transcribe: None,
        reply: Arc::new(|_, _| unreachable!()),
        notices: Arc::new(|key, _| {
            assert!(!key.contains(&ALICE.to_string()));
            Ok(vec![])
        }),
    };
    store.forward_notices(BOT, &checked).unwrap();
}

#[test]
fn receiver_recovers_conflict_without_restart_offset_loss_or_duplicate_sends() {
    struct Recovering {
        api: FakeTelegram,
        calls: RefCell<Vec<Option<i64>>>,
        identities: Cell<u32>,
        stop: Arc<AtomicBool>,
    }
    impl Transport for Recovering {
        fn identity(&self) -> std::result::Result<Bot, Error> {
            let attempts = self.identities.get();
            self.identities.set(attempts + 1);
            if attempts == 0 {
                Err(Error::Conflict)
            } else {
                Ok(bot())
            }
        }
        fn updates(&self, offset: Option<i64>) -> std::result::Result<Vec<Update>, Error> {
            let mut calls = self.calls.borrow_mut();
            calls.push(offset);
            match calls.len() {
                1 | 3 => Ok(vec![update(100, ALICE, None, "/help")]),
                2 => Err(Error::Conflict),
                4 => Ok(vec![]),
                _ => {
                    self.stop.store(true, Ordering::Release);
                    Ok(vec![])
                }
            }
        }
        fn create_topic(&self, chat: i64, name: &str) -> std::result::Result<i64, Error> {
            self.api.create_topic(chat, name)
        }
        fn send(
            &self,
            destination: &Destination,
            text: &str,
            entities: &[formatting::Entity],
        ) -> std::result::Result<i64, Error> {
            self.api.send(destination, text, entities)
        }
    }
    let store = setup(Database::open(std::path::Path::new(":memory:"), 500).unwrap());
    approve(&store);
    let stop = Arc::new(AtomicBool::new(false));
    let api = Recovering {
        api: FakeTelegram::default(),
        calls: RefCell::new(vec![]),
        identities: Cell::new(0),
        stop: stop.clone(),
    };
    let shared = Shared::default();
    let (wake, signal) = mpsc::channel();
    wake.send(()).unwrap();
    wake.send(()).unwrap();
    work(
        &api,
        &store,
        &shared,
        &stop,
        &signal,
        &|_, _, _, _| unreachable!(),
    )
    .unwrap();
    assert_eq!(
        *api.calls.borrow(),
        vec![None, Some(101), Some(101), Some(101), Some(101)]
    );
    assert_eq!(api.identities.get(), 2);
    assert_eq!(api.api.sent.borrow().len(), 1);
    assert_eq!(shared.identity.lock().unwrap().status, "Conectado");
}

#[test]
fn conflict_backoff_is_bounded_and_wake_interrupts_it() {
    let shared = Shared::default();
    let (wake, signal) = mpsc::channel();
    let mut attempts = 0;
    for seconds in [30, 60, 120, 240, 300, 300] {
        wake.send(()).unwrap();
        conflict_delay(&shared, &signal, &mut attempts);
        assert!(
            shared
                .identity
                .lock()
                .unwrap()
                .status
                .ends_with(&format!("{seconds} s"))
        );
    }
}

type UploadedAttachment = (i64, Option<i64>, i64, attachments::Kind, String, Vec<u8>);

struct FakeTelegram {
    sent: RefCell<Vec<(Destination, String)>>,
    styles: RefCell<Vec<Vec<formatting::Entity>>>,
    download: Option<Arc<audio::Download>>,
    uploads: RefCell<Vec<UploadedAttachment>>,
    failure: RefCell<Option<Error>>,
    next_id: Cell<i64>,
    created: RefCell<Vec<(i64, String)>>,
}

impl Default for FakeTelegram {
    fn default() -> Self {
        Self {
            sent: RefCell::new(vec![]),
            styles: RefCell::new(vec![]),
            download: None,
            uploads: RefCell::new(vec![]),
            failure: RefCell::new(None),
            next_id: Cell::new(100),
            created: RefCell::new(vec![]),
        }
    }
}

impl Transport for FakeTelegram {
    fn send_attachment(
        &self,
        d: &Destination,
        a: &attachments::Attachment,
    ) -> std::result::Result<i64, Error> {
        self.uploads.borrow_mut().push((
            d.chat_id,
            d.message_thread_id,
            d.reply_parameters.message_id,
            a.kind,
            a.name.clone(),
            a.read_verified().unwrap(),
        ));
        if let Some(error) = self.failure.borrow_mut().take() {
            return Err(error);
        }
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        Ok(id)
    }

    fn send_voice(&self, d: &Destination, audio: &[u8]) -> std::result::Result<i64, Error> {
        self.uploads.borrow_mut().push((
            d.chat_id,
            d.message_thread_id,
            d.reply_parameters.message_id,
            attachments::Kind::Voice,
            "respuesta.ogg".into(),
            audio.to_vec(),
        ));
        if let Some(error) = self.failure.borrow_mut().take() {
            return Err(error);
        }
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        Ok(id)
    }

    fn audio_download(&self) -> Option<Arc<audio::Download>> {
        self.download.clone()
    }
    fn identity(&self) -> std::result::Result<Bot, Error> {
        Ok(bot())
    }
    fn updates(&self, _: Option<i64>) -> std::result::Result<Vec<Update>, Error> {
        Ok(vec![])
    }
    fn create_topic(&self, chat: i64, name: &str) -> std::result::Result<i64, Error> {
        self.created.borrow_mut().push((chat, name.into()));
        Ok(889)
    }
    fn send(
        &self,
        destination: &Destination,
        text: &str,
        entities: &[formatting::Entity],
    ) -> std::result::Result<i64, Error> {
        self.styles.borrow_mut().push(entities.to_vec());
        let units = text.encode_utf16().count();
        assert!(
            entities
                .iter()
                .all(|e| e.length > 0 && e.offset + e.length <= units)
        );
        self.sent.borrow_mut().push((
            Destination {
                chat_id: destination.chat_id,
                message_thread_id: destination.message_thread_id,
                reply_parameters: api::ReplyParameters {
                    message_id: destination.reply_parameters.message_id,
                },
            },
            text.into(),
        ));
        if let Some(error) = self.failure.borrow_mut().take() {
            return Err(error);
        }
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        Ok(id)
    }
}

fn bot() -> Bot {
    Bot {
        id: BOT,
        username: Some("gennie_fixture_bot".into()),
        has_topics_enabled: false,
    }
}

fn update(id: i64, user: i64, topic: Option<i64>, text: &str) -> Update {
    serde_json::from_value(json!({
        "update_id":id,
        "message":{"message_id":id+1000,"message_thread_id":topic,"chat":{"id":user,"type":"private"},
            "from":{"id":user,"first_name":"Fixture","is_bot":false},"text":text}
    })).unwrap()
}

fn setup(db: Database) -> Store {
    let module = Telegram::new(None, |_, _, _, _| unreachable!());
    db.migrate("telegram", module.migrations()).unwrap();
    Store(db)
}

fn approve(store: &Store) {
    store
        .ingest(
            BOT,
            &[
                update(1, ALICE, None, "/start"),
                update(2, BOB, None, "/start"),
            ],
        )
        .unwrap();
    assert!(
        store
            .accounts(BOT)
            .unwrap()
            .iter()
            .all(|user| user.access == Access::Pending)
    );
    assert!(store.claim(BOT, false).unwrap().is_none());
    for user in [ALICE, BOB] {
        store.access(BOT, user, Access::Approved).unwrap();
    }
}

fn drain(transport: &FakeTelegram, store: &Store, bot: &Bot, response: &Respond) {
    let stop = Arc::new(AtomicBool::new(false));
    while step(transport, store, bot, &stop, response).unwrap() {}
}

#[test]
fn private_users_and_topics_preserve_their_own_context_and_destination_after_reopen() {
    let directory = std::env::temp_dir().join(format!(
        "gennie-telegram-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&directory).unwrap();
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _fixture = Fixture(directory.clone());
    let path = directory.join("telegram.sqlite");
    let store = setup(Database::open(&path, 500).unwrap());
    approve(&store);
    let api = FakeTelegram::default();
    assert_eq!(
        store
            .ingest(
                BOT,
                &[
                    update(7, ALICE, Some(75), "¿Qué recuerdas?"),
                    update(3, ALICE, Some(74), "alfa"),
                    update(4, BOB, Some(74), "beta"),
                    update(5, ALICE, Some(75), "gamma"),
                    update(6, ALICE, None, "general"),
                ]
            )
            .unwrap(),
        Some(8)
    );
    drain(&api, &store, &bot(), &|_, history, text, _| {
        Ok(format!(
            "{}:{}",
            history.first().map(|x| x.user.as_str()).unwrap_or("nuevo"),
            text
        ))
    });
    assert_eq!(api.sent.borrow().len(), 5);
    assert_eq!(api.sent.borrow()[4].1, "gamma:¿Qué recuerdas?");
    store.0.close().unwrap();

    let store = setup(Database::open(&path, 500).unwrap());
    store
        .ingest(
            BOT,
            &[
                update(5, ALICE, Some(75), "gamma"),
                update(8, BOB, Some(74), "segundo"),
                update(9, ALICE, Some(74), "segundo"),
                update(10, ALICE, None, "segundo"),
            ],
        )
        .unwrap();
    drain(&api, &store, &bot(), &|_, history, _, _| {
        Ok(history.first().unwrap().assistant.clone())
    });
    let sent = api.sent.borrow();
    let last: Vec<_> = sent[5..]
        .iter()
        .map(|(to, text)| {
            (
                to.chat_id,
                to.message_thread_id,
                to.reply_parameters.message_id,
                text.as_str(),
            )
        })
        .collect();
    assert_eq!(
        last,
        vec![
            (BOB, Some(74), 1008, "nuevo:beta"),
            (ALICE, Some(74), 1009, "nuevo:alfa"),
            (ALICE, None, 1010, "nuevo:general")
        ]
    );
    assert_eq!(
        serde_json::to_value(&sent[5].0).unwrap(),
        json!({"chat_id":BOB,"message_thread_id":74,"reply_parameters":{"message_id":1008}})
    );
    assert!(
        serde_json::to_value(&sent[7].0)
            .unwrap()
            .get("message_thread_id")
            .is_none()
    );
}

#[test]
fn blocked_and_nonprivate_messages_never_run_and_unknown_deliveries_are_never_retried() {
    let store = setup(Database::memory().unwrap());
    approve(&store);
    let mut group = update(3, ALICE, None, "ignorar");
    group.message.as_mut().unwrap().chat.kind = "group".into();
    store
        .ingest(
            BOT,
            &[
                group,
                update(4, ALICE, None, "bloqueado"),
                update(5, BOB, None, "inseguro"),
            ],
        )
        .unwrap();
    store.access(BOT, ALICE, Access::Blocked).unwrap();
    let api = FakeTelegram::default();
    *api.failure.borrow_mut() = Some(Error::Uncertain);
    drain(&api, &store, &bot(), &|_, _, text, _| {
        assert_eq!(text, "inseguro");
        Ok("respuesta".into())
    });
    assert_eq!(store.uncertain(BOT).unwrap(), 1);
    store.recover(BOT).unwrap();
    store
        .ingest(BOT, &[update(5, BOB, None, "inseguro")])
        .unwrap();
    drain(&api, &store, &bot(), &|_, _, _, _| {
        panic!("una actualización duplicada no debe procesarse")
    });
    assert_eq!(api.sent.borrow().len(), 1);
}

#[test]
fn new_conversation_resets_only_its_topic_or_creates_a_private_topic() {
    let store = setup(Database::memory().unwrap());
    approve(&store);
    store
        .ingest(
            BOT,
            &[
                update(3, ALICE, Some(5), "primero"),
                update(4, ALICE, Some(5), "/new"),
                update(5, ALICE, Some(5), "después"),
            ],
        )
        .unwrap();
    let api = FakeTelegram::default();
    drain(&api, &store, &bot(), &|_, history, _, _| {
        assert!(history.is_empty());
        Ok("respuesta".into())
    });

    store
        .ingest(
            BOT,
            &[
                update(6, BOB, Some(74), "/new Trabajo"),
                update(7, BOB, Some(74), "/help"),
            ],
        )
        .unwrap();
    let mut bot = bot();
    bot.has_topics_enabled = true;
    drain(&api, &store, &bot, &|_, _, _, _| {
        panic!("los comandos no se envían al modelo")
    });
    assert_eq!(*api.created.borrow(), vec![(BOB, "Trabajo".into())]);
    let sent = api.sent.borrow();
    assert_eq!(sent[3].0.chat_id, BOB);
    assert_eq!(sent[3].0.message_thread_id, Some(74));
    assert!(sent[3].1.contains("https://t.me/gennie_fixture_bot/889"));
    assert!(sent[4].1.contains("/new Nombre"));
}

#[test]
fn profile_and_revocation_are_bound_to_the_approved_user() {
    let store = setup(Database::memory().unwrap());
    assert!(store.profile(BOT, ALICE, Some("perfil")).is_err());
    approve(&store);
    store.profile(BOT, ALICE, Some("perfil_de_alice")).unwrap();

    let mut without_route = update(3, ALICE, None, "tema sin identificador");
    without_route.message.as_mut().unwrap().is_topic_message = true;
    store
        .ingest(
            BOT,
            &[
                without_route,
                update(4, ALICE, Some(9), "alfa"),
                update(5, BOB, Some(9), "beta"),
            ],
        )
        .unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let api = FakeTelegram::default();
    assert!(
        step(&api, &store, &bot(), &stop, &|profile, _, text, _| {
            assert_eq!((profile, text), (Some("perfil_de_alice"), "alfa"));
            Ok("respuesta A".into())
        })
        .unwrap()
    );

    let in_flight = store.claim(BOT, true).unwrap().unwrap();
    store.access(BOT, ALICE, Access::Blocked).unwrap();
    store.access(BOT, ALICE, Access::Approved).unwrap();
    store.defer(in_flight.id, 0).unwrap();
    drain(&api, &store, &bot(), &|profile, _, text, _| {
        assert_eq!((profile, text), (None, "beta"));
        Ok("respuesta B".into())
    });
    assert_eq!(api.sent.borrow().len(), 1);
    assert_eq!(api.sent.borrow()[0].0.chat_id, BOB);
}

#[test]
fn formatted_reports_survive_reopen_with_styles_and_without_duplicate_delivery() {
    let directory = std::env::temp_dir().join(format!(
        "gennie-format-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    struct Fixture(std::path::PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _fixture = Fixture(directory.clone());
    let path = directory.join("telegram.sqlite");
    let store = setup(Database::open(&path, 500).unwrap());
    approve(&store);
    store
        .ingest(BOT, &[update(10, ALICE, Some(9), "Informe")])
        .unwrap();
    let job = store.claim(BOT, false).unwrap().unwrap();
    let request = store.channel_request(BOT, &job).unwrap();
    store
        .0
        .with_connection(|c| {
            c.execute(
                "UPDATE telegram_updates SET state='processed' WHERE id=?1",
                [job.id],
            )?;
            Ok(())
        })
        .unwrap();
    let text = "🙂é".repeat(3000);
    let expected = text.clone();
    let source = channels::Integration {
        synthesize: None,
        live: None,
        media_root: None,
        transcribe: None,
        reply: Arc::new(|_, _| unreachable!()),
        notices: Arc::new(move |key, after| {
            assert_eq!(key, request.channel_key);
            Ok(if after < 901 {
                vec![channels::Notice {
                    id: 901,
                    text: format!("**{text}**"),
                    is_response: true,
                    spoken: None,
                    created_at: String::new(),
                }]
            } else {
                vec![]
            })
        }),
    };
    store.forward_notices(BOT, &source).unwrap();
    store.0.close().unwrap();
    drop(store);
    let store = setup(Database::open(&path, 500).unwrap());
    store.recover(BOT).unwrap();
    store.forward_notices(BOT, &source).unwrap();
    let api = FakeTelegram::default();
    drain(&api, &store, &bot(), &|_, _, _, _| unreachable!());
    assert_eq!(
        api.sent
            .borrow()
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<String>(),
        expected
    );
    assert_eq!(api.sent.borrow().len(), 3);
    for ((destination, text), styles) in api.sent.borrow().iter().zip(api.styles.borrow().iter()) {
        assert_eq!(destination.chat_id, ALICE);
        assert_eq!(destination.message_thread_id, Some(9));
        assert_eq!(destination.reply_parameters.message_id, 1010);
        assert_eq!(
            styles,
            &[formatting::Entity {
                kind: formatting::Kind::Bold,
                offset: 0,
                length: text.encode_utf16().count(),
                url: None
            }]
        );
    }
    store.forward_notices(BOT, &source).unwrap();
    drain(&api, &store, &bot(), &|_, _, _, _| unreachable!());
    assert_eq!(api.sent.borrow().len(), 3);
    store.0.close().unwrap();
}

#[test]
fn formatting_upgrade_preserves_receipts_and_formats_legacy_pending_text() {
    let db = Database::memory().unwrap();
    let module = Telegram::new(None, |_, _, _, _| unreachable!());
    db.migrate("telegram", &module.migrations()[..4]).unwrap();
    let store = Store(db.clone());
    store
        .ingest(BOT, &[update(1, ALICE, None, "/start")])
        .unwrap();
    store.access(BOT, ALICE, Access::Approved).unwrap();
    db.with_connection(|c| {
        for (update_id,state) in [(10,"ready"),(11,"sent"),(12,"uncertain")] {
            c.execute("INSERT INTO telegram_updates(bot_id,update_id,user_id,chat_id,topic_id,message_id,reply,state) VALUES(?1,?2,?3,?3,0,?2,'**Hola**',?4)",gennie_db::params![BOT,update_id,ALICE,state])?;
        }
        Ok(())
    }).unwrap();
    db.migrate("telegram", module.migrations()).unwrap();
    let api = FakeTelegram::default();
    drain(&api, &store, &bot(), &|_, _, _, _| unreachable!());
    assert_eq!(api.sent.borrow().len(), 1);
    assert_eq!(api.sent.borrow()[0].1, "Hola");
    assert_eq!(api.styles.borrow()[0][0].kind, formatting::Kind::Bold);
    assert_eq!(store.uncertain(BOT).unwrap(), 1);
}

fn audio_update(id: i64, user: i64, topic: Option<i64>, voice: bool) -> Update {
    let mut update = update(id, user, topic, "");
    let message = update.message.as_mut().unwrap();
    message.text = None;
    let audio = Some(audio::Audio {
        file_id: "fixture_audio_id".into(),
        duration: 4,
        file_size: Some(7),
        file_name: None,
        mime_type: None,
    });
    if voice {
        message.voice = audio;
    } else {
        message.audio = audio;
    }
    update
}
fn finish_audio(store: &Store, api: &FakeTelegram, integration: Arc<channels::Integration>) {
    let mut generation = None;
    assert!(
        step_integrated(
            api,
            store,
            &bot(),
            &Arc::new(AtomicBool::new(false)),
            &|_, _, _, _| unreachable!(),
            Some(&integration),
            &mut generation
        )
        .unwrap()
    );
    generation
        .take()
        .expect("Audio en segundo plano")
        .finish(store)
        .unwrap();
}

#[test]
fn voice_and_audio_use_the_same_channel_with_full_transcript_and_one_download() {
    for voice in [true, false] {
        let store = setup(Database::memory().unwrap());
        approve(&store);
        store
            .profile(BOT, ALICE, Some("configured-profile"))
            .unwrap();
        let mut update = audio_update(10, ALICE, Some(9), voice);
        update.message.as_mut().unwrap().caption = Some("/new resume este audio".into());
        store.ingest(BOT, &[update]).unwrap();
        store
            .ingest(BOT, &[audio_update(10, ALICE, Some(9), voice)])
            .unwrap();
        let downloads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = downloads.clone();
        let api = FakeTelegram {
            download: Some(Arc::new(move |id, stop| {
                assert_eq!(id, "fixture_audio_id");
                assert!(!stop.load(Ordering::Acquire));
                counter.fetch_add(1, Ordering::AcqRel);
                Ok(b"fixture".to_vec())
            })),
            ..Default::default()
        };
        let received = Arc::new(Mutex::new(vec![]));
        let requests = received.clone();
        let transcript = "Quiero revisar mis mensajes. ".repeat(40);
        let expected = format!("/new resume este audio\n\n{}", transcript.trim());
        let source = Arc::new(channels::Integration {
            synthesize: None,
            live: None,
            media_root: None,
            transcribe: Some(Arc::new(move |bytes, _| {
                assert_eq!(bytes, b"fixture");
                Ok(transcript.clone())
            })),
            reply: Arc::new(move |request, _| {
                requests.lock().unwrap().push(request.clone());
                Ok("Terminado".into())
            }),
            notices: Arc::new(|_, after| {
                Ok(if after < 1001 {
                    vec![channels::Notice {
                        id: 1001,
                        text: "**Terminado**".into(),
                        is_response: true,
                        spoken: None,
                        created_at: String::new(),
                    }]
                } else {
                    vec![]
                })
            }),
        });
        finish_audio(&store, &api, source.clone());
        assert_eq!(downloads.load(Ordering::Acquire), 1);
        let requests = received.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].text, expected);
        assert_eq!(
            requests[0].profile_id.as_deref(),
            Some("configured-profile")
        );
        assert_eq!(
            requests[0].channel_key,
            format!("telegram:{BOT}:{ALICE}:{ALICE}:9:0:configured-profile")
        );
        drop(requests);
        store.0.with_connection(|c| {
            let (input,audio,state,reset):(String,Option<String>,String,bool) = c.query_row("SELECT input,audio_input,state,reset FROM telegram_updates WHERE update_id=10",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
            assert_eq!(input,expected);assert!(audio.is_none());assert_eq!(state,"processed");assert!(!reset);Ok(())
        }).unwrap();
        store.forward_notices(BOT, &source).unwrap();
        drain(&api, &store, &bot(), &|_, _, _, _| unreachable!());
        assert_eq!(api.sent.borrow().len(), 1);
        assert_eq!(api.sent.borrow()[0].0.message_thread_id, Some(9));
        assert_eq!(api.sent.borrow()[0].0.reply_parameters.message_id, 1010);
        assert_eq!(api.sent.borrow()[0].1, "Terminado");
        assert_eq!(api.styles.borrow()[0][0].kind, formatting::Kind::Bold);
    }
}
#[test]
fn voice_replies_follow_audio_origin_and_fall_back_only_when_safe() {
    for (audio_origin, response, with_photo, synth_fails, upload_error) in [
        (true, true, false, false, None),
        (false, true, false, false, None),
        (true, false, false, false, None),
        (true, true, true, false, None),
        (true, true, false, true, None),
        (true, true, false, false, Some(Error::Rejected)),
        (true, true, false, false, Some(Error::Uncertain)),
    ] {
        let store = setup(Database::memory().unwrap());
        approve(&store);
        let incoming = if audio_origin {
            audio_update(10, ALICE, Some(9), true)
        } else {
            update(10, ALICE, Some(9), "Hola")
        };
        store.ingest(BOT, &[incoming]).unwrap();
        let api = FakeTelegram {
            download: Some(Arc::new(|_, _| Ok(b"audio".to_vec()))),
            ..Default::default()
        };
        let synthesis_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls = synthesis_calls.clone();
        let source = Arc::new(channels::Integration {
            synthesize: Some(Arc::new(move |text, spoken, _| {
                assert_eq!(text, "Terminado");
                assert_eq!(
                    spoken,
                    Some("[warmly] Terminado. <break time=\"0.3s\"/> Podemos seguir.")
                );
                calls.fetch_add(1, Ordering::AcqRel);
                if synth_fails {
                    Err("Voz no disponible".into())
                } else {
                    Ok(Some(b"OggS fixture".to_vec()))
                }
            })),
            transcribe: Some(Arc::new(|_, _| Ok("Hola".into()))),
            live: None,
            media_root: None,
            reply: Arc::new(move |request, _| {
                assert_eq!(request.voice_reply, audio_origin);
                Ok("Terminado".into())
            }),
            notices: Arc::new(move |_, after| {
                Ok((after < 2000)
                    .then(|| channels::Notice {
                        id: 2000,
                        text: "**Terminado**".into(),
                        is_response: response,
                        spoken: Some(
                            "[warmly] Terminado. <break time=\"0.3s\"/> Podemos seguir.".into(),
                        ),
                        created_at: String::new(),
                    })
                    .into_iter()
                    .collect())
            }),
        });
        finish_audio(&store, &api, source.clone());
        if with_photo {
            let root = std::env::temp_dir().join(format!(
                "gennie-voice-photo-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
            ));
            std::fs::create_dir(&root).unwrap();
            let photo = root.join("imagen.jpg");
            std::fs::write(&photo, b"fixture").unwrap();
            let module = Telegram::new(None, |_, _, _, _| unreachable!());
            let controller = module.controller(store.0.clone());
            controller
                .attach_file(
                    &format!("telegram:{BOT}:{ALICE}:{ALICE}:9:0"),
                    &root.join("cache"),
                    &photo,
                    attachments::Kind::Photo,
                    "",
                    true,
                )
                .unwrap();
            assert!(
                step_integrated(
                    &api,
                    &store,
                    &bot(),
                    &Arc::new(AtomicBool::new(false)),
                    &|_, _, _, _| unreachable!(),
                    Some(&source),
                    &mut None,
                )
                .unwrap()
            );
            std::fs::remove_dir_all(root).unwrap();
            assert_eq!(api.uploads.borrow()[0].3, attachments::Kind::Photo);
            api.uploads.borrow_mut().clear();
        }
        store.forward_notices(BOT, &source).unwrap();
        store.forward_notices(BOT, &source).unwrap();
        let rejected = upload_error == Some(Error::Rejected);
        let uncertain = upload_error == Some(Error::Uncertain);
        *api.failure.borrow_mut() = upload_error;
        assert!(
            step_integrated(
                &api,
                &store,
                &bot(),
                &Arc::new(AtomicBool::new(false)),
                &|_, _, _, _| unreachable!(),
                Some(&source),
                &mut None,
            )
            .unwrap()
        );
        let attempted = audio_origin && response && !with_photo;
        assert_eq!(
            synthesis_calls.load(Ordering::Acquire),
            usize::from(attempted)
        );
        if attempted && !synth_fails {
            let uploads = api.uploads.borrow();
            assert_eq!(uploads.len(), 1);
            assert_eq!(
                (uploads[0].0, uploads[0].1, uploads[0].2, uploads[0].3),
                (ALICE, Some(9), 1010, attachments::Kind::Voice)
            );
        } else {
            assert!(api.uploads.borrow().is_empty());
        }
        let text_expected = !attempted || synth_fails || rejected;
        assert_eq!(api.sent.borrow().len(), usize::from(text_expected));
        if text_expected {
            assert_eq!(api.sent.borrow()[0].1, "Terminado");
            assert_eq!(api.styles.borrow()[0][0].kind, formatting::Kind::Bold);
        }
        assert_eq!(store.uncertain(BOT).unwrap(), u32::from(uncertain));
        assert!(store.claim(BOT, true).unwrap().is_none());
    }
}

#[test]
fn audio_limits_and_transcription_errors_respond_without_calling_the_bot() {
    for case in 0..5 {
        let store = setup(Database::memory().unwrap());
        approve(&store);
        let mut update = audio_update(10, ALICE, None, true);
        if case == 0 {
            update
                .message
                .as_mut()
                .unwrap()
                .voice
                .as_mut()
                .unwrap()
                .duration = 301;
        }
        if case == 1 {
            update
                .message
                .as_mut()
                .unwrap()
                .voice
                .as_mut()
                .unwrap()
                .file_size = Some(audio::MAX_BYTES as u64 + 1);
        }
        store.ingest(BOT, &[update]).unwrap();
        let api = FakeTelegram {
            download: Some(Arc::new(move |_, _| {
                assert!(case >= 2);
                Ok(b"fixture".to_vec())
            })),
            ..Default::default()
        };
        let source = Arc::new(channels::Integration {
            synthesize: None,
            live: None,
            media_root: None,
            transcribe: Some(Arc::new(move |_, _| match case {
                2 => Err("La transcripción local está desactivada en Ajustes".into()),
                3 => Ok(" ".into()),
                4 => Ok("a".repeat(16_385)),
                _ => unreachable!(),
            })),
            reply: Arc::new(|_, _| unreachable!("No hay texto válido para el bot")),
            notices: Arc::new(|_, _| Ok(vec![])),
        });
        finish_audio(&store, &api, source);
        drain(&api, &store, &bot(), &|_, _, _, _| unreachable!());
        let sent = api.sent.borrow();
        assert_eq!(sent.len(), 1);
        assert!(sent[0].1.starts_with("No pude procesar tu audio."));
        assert!(!sent[0].1.contains("fixture_audio_id"));
    }
}
#[test]
fn revoked_audio_never_reaches_transcription_or_chat() {
    let store = setup(Database::memory().unwrap());
    approve(&store);
    store
        .ingest(BOT, &[audio_update(10, ALICE, None, true)])
        .unwrap();
    let revoke = store.clone();
    let api = FakeTelegram {
        download: Some(Arc::new(move |_, _| {
            revoke.access(BOT, ALICE, Access::Blocked)?;
            Ok(b"fixture".to_vec())
        })),
        ..Default::default()
    };
    let source = Arc::new(channels::Integration {
        synthesize: None,
        live: None,
        media_root: None,
        transcribe: Some(Arc::new(|_, _| unreachable!())),
        reply: Arc::new(|_, _| unreachable!()),
        notices: Arc::new(|_, _| Ok(vec![])),
    });
    finish_audio(&store, &api, source);
    drain(&api, &store, &bot(), &|_, _, _, _| unreachable!());
    assert!(api.sent.borrow().is_empty());
}
#[test]
fn pending_and_nonprivate_audio_is_ignored_before_downloading() {
    let store = setup(Database::memory().unwrap());
    let mut group = audio_update(11, BOB, None, true);
    group.message.as_mut().unwrap().chat.kind = "group".into();
    store
        .ingest(BOT, &[audio_update(10, ALICE, None, true), group])
        .unwrap();
    assert!(store.claim(BOT, false).unwrap().is_none());
    store
        .0
        .with_connection(|c| {
            let count: i64 = c.query_row(
                "SELECT count(*) FROM telegram_updates WHERE audio_input IS NOT NULL",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(count, 0);
            Ok(())
        })
        .unwrap();
}
#[test]
fn stopping_an_audio_generation_cancels_and_joins_the_transcriber() {
    let store = setup(Database::memory().unwrap());
    approve(&store);
    store
        .ingest(BOT, &[audio_update(10, ALICE, None, true)])
        .unwrap();
    let (entered, received) = mpsc::channel();
    let ended = Arc::new(AtomicBool::new(false));
    let finished = ended.clone();
    let source = Arc::new(channels::Integration {
        synthesize: None,
        live: None,
        media_root: None,
        transcribe: Some(Arc::new(move |_, stop| {
            entered.send(()).unwrap();
            while !stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(2));
            }
            finished.store(true, Ordering::Release);
            Err("Cancelada".into())
        })),
        reply: Arc::new(|_, _| unreachable!()),
        notices: Arc::new(|_, _| Ok(vec![])),
    });
    let api = FakeTelegram {
        download: Some(Arc::new(|_, _| Ok(b"fixture".to_vec()))),
        ..Default::default()
    };
    let mut generation = None;
    step_integrated(
        &api,
        &store,
        &bot(),
        &Arc::new(AtomicBool::new(false)),
        &|_, _, _, _| unreachable!(),
        Some(&source),
        &mut generation,
    )
    .unwrap();
    received.recv_timeout(Duration::from_secs(2)).unwrap();
    drop(generation);
    assert!(ended.load(Ordering::Acquire));
    assert!(api.sent.borrow().is_empty());
}

fn media_fixture() -> (Store, Controller, std::path::PathBuf, channels::Request) {
    let store = setup(Database::memory().unwrap());
    approve(&store);
    store
        .ingest(BOT, &[update(10, ALICE, Some(9), "Envíame la captura")])
        .unwrap();
    let job = store.claim(BOT, false).unwrap().unwrap();
    let request = store.channel_request(BOT, &job).unwrap();
    let module = Telegram::new(None, |_, _, _, _| unreachable!());
    let controller = module.controller(store.0.clone());
    let root = std::env::temp_dir().join(format!(
        "gennie-attachments-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    (store, controller, root, request)
}
#[test]
fn attachments_upload_exact_bytes_to_the_origin_and_confirm_each_receipt_once() {
    let (store, controller, root, request) = media_fixture();
    let source = root.join("captura.png");
    std::fs::write(&source, b"fixture-image-data").unwrap();
    let receipt = controller
        .attach_file(
            &request.channel_key,
            &root.join("cache"),
            &source,
            attachments::Kind::Photo,
            "Captura",
            true,
        )
        .unwrap();
    assert_eq!(receipt.status, "ready");
    assert!(receipt.message_id.is_none());
    let again = controller
        .attach_file(
            &request.channel_key,
            &root.join("cache"),
            &source,
            attachments::Kind::Photo,
            "Captura",
            true,
        )
        .unwrap();
    assert_eq!(receipt.attachment.id, again.attachment.id);
    // El original cambia después de encolarse: se entrega la instantánea confirmada.
    std::fs::write(&source, b"changed").unwrap();
    let api = FakeTelegram::default();
    assert!(
        step(
            &api,
            &store,
            &bot(),
            &Arc::new(AtomicBool::new(false)),
            &|_, _, _, _| unreachable!()
        )
        .unwrap()
    );
    let sent = api.uploads.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0],
        (
            ALICE,
            Some(9),
            1010,
            attachments::Kind::Photo,
            "captura.png".into(),
            b"fixture-image-data".to_vec()
        )
    );
    drop(sent);
    let confirmed = controller
        .attachment_receipt(&request.channel_key, receipt.attachment.id)
        .unwrap();
    assert_eq!(confirmed.status, "sent");
    assert_eq!(confirmed.message_id, Some(100));
    let again = controller.attach_file(
        &request.channel_key,
        &root.join("cache"),
        &receipt.attachment.path,
        attachments::Kind::Document,
        "",
        false,
    );
    // Un archivo saliente también pertenece al chat; no requiere acceso global al disco.
    assert!(again.is_ok(), "{again:?}");
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn uncertain_attachment_is_not_reuploaded_and_other_chats_cannot_read_it() {
    let (store, controller, root, request) = media_fixture();
    let source = root.join("informe.pdf");
    std::fs::write(&source, b"%PDF-fixture").unwrap();
    let receipt = controller
        .attach_file(
            &request.channel_key,
            &root.join("cache"),
            &source,
            attachments::Kind::Document,
            "",
            true,
        )
        .unwrap();
    assert!(
        controller
            .attachment("telegram:other", receipt.attachment.id)
            .is_err()
    );
    let api = FakeTelegram::default();
    *api.failure.borrow_mut() = Some(Error::Uncertain);
    assert!(
        step(
            &api,
            &store,
            &bot(),
            &Arc::new(AtomicBool::new(false)),
            &|_, _, _, _| unreachable!()
        )
        .unwrap()
    );
    store.recover(BOT).unwrap();
    let repeat = controller
        .attach_file(
            &request.channel_key,
            &root.join("cache"),
            &source,
            attachments::Kind::Document,
            "",
            true,
        )
        .unwrap();
    assert_eq!(repeat.status, "uncertain");
    assert_eq!(repeat.attachment.id, receipt.attachment.id);
    assert_eq!(api.uploads.borrow().len(), 1);
    assert!(store.claim(BOT, true).unwrap().is_none());
    store.access(BOT, ALICE, Access::Blocked).unwrap();
    assert!(
        controller
            .attachment(&request.channel_key, receipt.attachment.id)
            .is_err()
    );
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn photos_documents_videos_stickers_and_shared_data_reach_the_same_chat() {
    for kind in [
        "photo",
        "document",
        "video",
        "animation",
        "sticker",
        "video_note",
        "contact",
        "location",
        "venue",
        "poll",
        "dice",
    ] {
        let (store, _, root, _) = media_fixture();
        store
            .0
            .with_connection(|c| {
                c.execute(
                    "UPDATE telegram_updates SET state='processed' WHERE update_id=10",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let mut incoming = update(11, ALICE, Some(9), "");
        let message = incoming.message.as_mut().unwrap();
        message.text = None;
        message.caption = Some("Mira este adjunto".into());
        let mut image = Vec::new();
        image::DynamicImage::new_rgb8(12, 12)
            .write_to(
                &mut std::io::Cursor::new(&mut image),
                image::ImageFormat::Png,
            )
            .unwrap();
        let payload = if kind == "photo" {
            image.clone()
        } else {
            b"datos del archivo".to_vec()
        };
        let value = if kind == "photo" {
            json!([{"file_id":"small","width":1,"height":1},{"file_id":"large","width":12,"height":12,"file_size":payload.len()}])
        } else if matches!(kind, "contact" | "location" | "venue" | "poll" | "dice") {
            json!({"shared":"fixture"})
        } else {
            json!({"file_id":"file","file_size":payload.len(),"file_name":"../../archivo.dat","mime_type":"application/octet-stream"})
        };
        message.extra.insert(kind.into(), value);
        store.ingest(BOT, &[incoming]).unwrap();
        let requests = Arc::new(Mutex::new(vec![]));
        let captured = requests.clone();
        let source = Arc::new(channels::Integration {
            synthesize: None,
            live: None,
            media_root: Some(root.join("cache")),
            transcribe: None,
            reply: Arc::new(move |r, _| {
                captured.lock().unwrap().push(r.clone());
                Ok("Recibido".into())
            }),
            notices: Arc::new(|_, _| Ok(vec![])),
        });
        let api = FakeTelegram {
            download: Some(Arc::new(move |id, _| {
                if kind == "photo" {
                    assert_eq!(id, "large");
                }
                Ok(payload.clone())
            })),
            ..Default::default()
        };
        finish_audio(&store, &api, source);
        let received = requests.lock().unwrap();
        assert_eq!(received.len(), 1, "{kind}");
        assert!(received[0].text.contains("Mira este adjunto"));
        assert!(received[0].attachment_context.is_some());
        assert!(!received[0].text.contains("chat_attachment_read"));
        assert_eq!(received[0].images.len(), usize::from(kind == "photo"));
        if kind == "photo" {
            assert!(received[0].images[0].starts_with("data:image/jpeg;base64,"));
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn an_album_is_one_turn_and_never_absorbs_another_users_files() {
    let (store, _, root, _) = media_fixture();
    store
        .0
        .with_connection(|c| {
            c.execute(
                "UPDATE telegram_updates SET state='processed' WHERE update_id=10",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let mut image = Vec::new();
    image::DynamicImage::new_rgb8(8, 8)
        .write_to(
            &mut std::io::Cursor::new(&mut image),
            image::ImageFormat::Png,
        )
        .unwrap();
    for (id, user, caption) in [
        (11, ALICE, "Compara estas dos fotos"),
        (12, ALICE, "Segunda foto"),
        (13, BOB, "Otro usuario"),
    ] {
        let mut u = update(id, user, Some(9), "");
        let m = u.message.as_mut().unwrap();
        m.text = None;
        m.caption = Some(caption.into());
        m.extra.insert("media_group_id".into(), json!("same_group"));
        m.extra.insert(
            "photo".into(),
            json!([{"file_id":format!("photo_{id}"),"width":8,"height":8,"file_size":image.len()}]),
        );
        store.ingest(BOT, &[u]).unwrap();
    }
    assert!(
        store.claim(BOT, false).unwrap().is_none(),
        "Espera a reunir el álbum"
    );
    // Avanza el reloj del fixture sin esperar tiempo real.
    store
        .0
        .with_connection(|c| {
            c.execute(
                "UPDATE telegram_updates SET available_at=unixepoch()-1 WHERE state='queued'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let received = Arc::new(Mutex::new(vec![]));
    let seen = received.clone();
    let source = Arc::new(channels::Integration {
        synthesize: None,
        live: None,
        media_root: Some(root.join("cache")),
        transcribe: None,
        reply: Arc::new(move |r, _| {
            seen.lock().unwrap().push(r.clone());
            Ok("Comparadas".into())
        }),
        notices: Arc::new(|_, _| Ok(vec![])),
    });
    let api = FakeTelegram {
        download: Some(Arc::new(move |id, _| {
            assert_ne!(id, "photo_13");
            Ok(image.clone())
        })),
        ..Default::default()
    };
    finish_audio(&store, &api, source);
    let requests = received.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].images.len(), 2);
    assert!(requests[0].text.contains("Segunda foto"));
    assert!(!requests[0].text.contains("Otro usuario"));
    let next = store.claim(BOT, false).unwrap().unwrap();
    assert_eq!(next.user_id, BOB);
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn queued_attachment_detects_same_size_tampering_and_denies_unshared_files() {
    let (store, controller, root, request) = media_fixture();
    let source = root.join("archivo.bin");
    std::fs::write(&source, b"original").unwrap();
    assert!(
        controller
            .attach_file(
                &request.channel_key,
                &root.join("cache"),
                &source,
                attachments::Kind::Document,
                "",
                false
            )
            .is_err()
    );
    let receipt = controller
        .attach_file(
            &request.channel_key,
            &root.join("cache"),
            &source,
            attachments::Kind::Document,
            "",
            true,
        )
        .unwrap();
    std::fs::write(&receipt.attachment.path, b"modified").unwrap();
    assert!(receipt.attachment.read_verified().is_err());
    // La reserva sigue pendiente; una alteración no se convierte en recibo de entrega.
    assert_eq!(
        controller
            .attachment_receipt(&request.channel_key, receipt.attachment.id)
            .unwrap()
            .status,
        "ready"
    );
    store.access(BOT, ALICE, Access::Blocked).unwrap();
    assert!(store.claim(BOT, true).unwrap().is_none());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "Dos turnos reales con imagen sintética y MCP; sin receptor ni envíos a Telegram, máximo 45 s"]
fn real_chat_sees_an_image_and_queues_the_requested_attachment() {
    use gennie_core::{AppModule, AppState};
    use sha2::Digest;
    struct Folder(std::path::PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let path = std::env::temp_dir().join(format!(
        "gennie-image-probe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&path).unwrap();
    let folder = Folder(path.canonicalize().unwrap());
    let db = gennie_db::Database::memory().unwrap();
    let presence = gennie_presence::PresenceModule::default();
    let module = gennie_llm::LlmModule::with_journal(presence.conversation_journal(db.clone()));
    let telegram_module = Telegram::new(None, |_, _, _, _| unreachable!());
    db.migrate("presence", presence.migrations()).unwrap();
    db.migrate("llm", module.migrations()).unwrap();
    db.migrate("telegram", telegram_module.migrations())
        .unwrap();
    let mut profile = gennie_employees::load(&db, gennie_employees::Role::Bot).unwrap();
    profile.model = "gpt-6.2-sol".into();
    profile.effort = Some("medium".into());
    profile.read_files = false;
    profile.write_files = false;
    profile.run_commands = false;
    profile.local_actions = false;
    gennie_employees::save(&db, &profile).unwrap();
    let settings = gennie_employees::runtime_settings(&db, gennie_employees::Role::Bot).unwrap();
    let key = "telegram:fixture:1:1:0:0";
    let path = folder.0.join("foto.png");
    image::RgbImage::from_pixel(64, 64, image::Rgb([255, 0, 0]))
        .save(&path)
        .unwrap();
    let bytes = std::fs::read(&path).unwrap();
    // Fixture privada de entrada; las operaciones bajo prueba usan las API propietarias.
    db.with_connection(|c| {
            c.execute("INSERT INTO telegram_users(bot_id,user_id,name,access) VALUES(1,1,'Fixture','approved')",[])?;
            c.execute("INSERT INTO telegram_channel_routes(channel_key,bot_id,user_id,chat_id,topic_id,reply_to_message_id) VALUES(?1,1,1,1,0,100)",[key])?;
            c.execute("INSERT INTO telegram_attachments(id,channel_key,direction,kind,name,mime_type,path,bytes,caption,dedupe_key,digest) VALUES(1,?1,'incoming','photo','foto.png','image/png',?2,?3,'','fixture',?4)",gennie_db::params![key,path.to_str().unwrap(),i64::try_from(bytes.len())?,sha2::Sha256::digest(&bytes).iter().map(|b|format!("{b:02x}")).collect::<String>()])?;Ok(())
        }).unwrap();
    let controller = telegram_module.controller(db.clone());
    let invocation = module.invocation_context();
    let source_db = db.clone();
    let context: crate::tools::ContextProvider = Arc::new(move || {
        let thread = invocation
            .lock()
            .map_err(|_| "Origen inválido")?
            .clone()
            .ok_or("Sin turno")?;
        let key =
            gennie_presence::channels::key_for_thread(&source_db, &thread)?.ok_or("Sin origen")?;
        Ok(crate::tools::Channel {
            key,
            read_files: false,
        })
    });
    let mut registry = gennie_mcp::Registry::default();
    registry
        .register(crate::tools::contextual_tools(
            controller.clone(),
            folder.0.join("cache"),
            context,
            Arc::new(|_, _| false),
        ))
        .unwrap();
    let helper = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/gennie");
    let mut server = gennie_mcp::Server::start(registry, &helper).unwrap();
    module.configure_tools(server.launch()).unwrap();
    let state = AppState {
        config: Arc::new(gennie_config::Config {
            database_path: folder.0.join("gennie.sqlite"),
            db_busy_timeout_ms: 500,
        }),
        db: db.clone(),
        shutdown: Default::default(),
    };
    module.start(&state).unwrap();
    let stopping = Arc::new(AtomicBool::new(false));
    let deadline = stopping.clone();
    let (done, finished) = std::sync::mpsc::channel();
    let watchdog = std::thread::spawn(move || {
        if finished.recv_timeout(Duration::from_secs(45)).is_err() {
            deadline.store(true, Ordering::Release);
        }
    });
    let delivery_stop = Arc::new(AtomicBool::new(false));
    let delivery_signal = delivery_stop.clone();
    let delivery_store = Store(db.clone());
    let sender = std::thread::spawn(move || {
        let api = FakeTelegram::default();
        api.next_id.set(1000);
        while !delivery_signal.load(Ordering::Acquire) {
            step(
                &api,
                &delivery_store,
                &Bot {
                    id: 1,
                    username: None,
                    has_topics_enabled: false,
                },
                &Arc::new(AtomicBool::new(false)),
                &|_, _, _, _| unreachable!(),
            )
            .unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        api.uploads.into_inner()
    });
    let outcome = (|| -> Result<()> {
        let image = format!(
            "data:image/jpeg;base64,{}",
            attachments::preview_image(&path)?
        );
        let first = module.reply_in_channel_with_media(
            key,
            "¿De qué color es la imagen adjunta?",
            &[image],
            Some("{\"files\":[{\"id\":1,\"name\":\"foto.png\",\"kind\":\"photo\"}]}"),
            &settings,
            stopping.clone(),
        )?;
        println!("Respuesta de visión sintética: {first}");
        if !first.to_lowercase().contains("roj") {
            return Err("No reconoció la imagen nativa".into());
        }
        let second = module.reply_in_channel(
            key,
            "Envíame de vuelta esa misma imagen como una foto visible en este chat.",
            &settings,
            stopping,
        )?;
        println!("Respuesta con entrega simulada: {second}");
        let files = controller.attachments(key)?;
        let outgoing = files
            .into_iter()
            .find(|a| a.id != 1)
            .ok_or("No encoló el adjunto pedido")?;
        if controller.attachment_bytes(key, outgoing.id)? != bytes {
            return Err("No conservó los bytes de la imagen".into());
        }
        let receipt = controller.attachment_receipt(key, outgoing.id)?;
        if receipt.attachment.kind != attachments::Kind::Photo {
            return Err("No eligió la entrega como foto pedida".into());
        }
        if receipt.status != "sent" || receipt.message_id.is_none() {
            return Err("Fabricó un recibo de Telegram".into());
        }
        Ok(())
    })();
    let _ = done.send(());
    watchdog.join().unwrap();
    delivery_stop.store(true, Ordering::Release);
    let delivered = sender.join().unwrap();
    module.stop(&state).unwrap();
    server.stop().unwrap();
    outcome.unwrap();
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].0, 1);
    assert_eq!(delivered[0].2, 100);
    assert_eq!(delivered[0].5, bytes);
}

#[test]
fn original_voice_can_be_sent_back_without_a_remote_transcription() {
    let (store, controller, root, _) = media_fixture();
    store
        .0
        .with_connection(|c| {
            c.execute(
                "UPDATE telegram_updates SET state='processed' WHERE update_id=10",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let mut input = audio_update(11, ALICE, Some(9), true);
    input
        .message
        .as_mut()
        .unwrap()
        .voice
        .as_mut()
        .unwrap()
        .file_name = Some("nota.ogg".into());
    store.ingest(BOT, &[input]).unwrap();
    let api = FakeTelegram {
        download: Some(Arc::new(|_, _| Ok(b"OggSfixture".to_vec()))),
        ..Default::default()
    };
    let received = Arc::new(Mutex::new(vec![]));
    let captured = received.clone();
    let integration = Arc::new(channels::Integration {
        synthesize: None,
        live: None,
        media_root: Some(root.join("cache")),
        transcribe: Some(Arc::new(|_, _| Ok("Texto reconocido localmente".into()))),
        reply: Arc::new(move |r, _| {
            captured.lock().unwrap().push(r.clone());
            Ok("Recibido".into())
        }),
        notices: Arc::new(|_, _| Ok(vec![])),
    });
    finish_audio(&store, &api, integration);
    let request = received.lock().unwrap()[0].clone();
    let files = controller.attachments(&request.channel_key).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].kind, attachments::Kind::Voice);
    assert_eq!(files[0].name, "nota.ogg");
    assert_eq!(
        controller
            .attachment_transcript(&request.channel_key, files[0].id)
            .unwrap()
            .as_deref(),
        Some("Texto reconocido localmente")
    );
    let key = request.channel_key.clone();
    let mut toolset = tools::contextual_tools(
        controller.clone(),
        root.join("cache"),
        Arc::new(move || {
            Ok(tools::Channel {
                key: key.clone(),
                read_files: false,
            })
        }),
        Arc::new(|_, _| false),
    );
    let reader = toolset
        .iter_mut()
        .find(|t| t.definition["name"] == "chat_attachment_read")
        .unwrap();
    let result = (reader.call)(
        json!({"id":files[0].id}),
        gennie_mcp::CallContext::default(),
    )
    .unwrap();
    assert_eq!(result["transcript"], "Texto reconocido localmente");
    assert!(
        result.get("__gennie_mcp_output_v1").is_none(),
        "No transfiere bytes de audio al modelo remoto"
    );
    controller
        .attach_file_selected(
            &request.channel_key,
            &root.join("cache"),
            &files[0].path,
            None,
            "",
            false,
        )
        .unwrap();
    step(
        &api,
        &store,
        &bot(),
        &Arc::new(AtomicBool::new(false)),
        &|_, _, _, _| unreachable!(),
    )
    .unwrap();
    assert_eq!(api.uploads.borrow()[0].3, attachments::Kind::Voice);
    assert_eq!(api.uploads.borrow()[0].5, b"OggSfixture");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn transparent_images_keep_visible_content_in_the_model_preview() {
    use base64::Engine;
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 0, 0]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(image)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(attachments::preview_bytes(&bytes).unwrap())
        .unwrap();
    let pixel = image::load_from_memory(&jpeg)
        .unwrap()
        .to_rgb8()
        .get_pixel(0, 0)
        .0;
    assert!(pixel.iter().all(|channel| *channel > 245));
    assert!(attachments::preview_bytes(b"not an image").is_err());
}

#[test]
fn menu_voice_reuses_the_approved_private_chat_without_creating_a_telegram_message() {
    let db = Database::memory().unwrap();
    let module = Telegram::new(None, |_, _, _, _| unreachable!());
    db.migrate("telegram", module.migrations()).unwrap();
    let store = Store(db.clone());
    store
        .ingest(
            BOT,
            &[
                update(1, ALICE, None, "/start"),
                update(2, BOB, None, "/start"),
            ],
        )
        .unwrap();
    store.access(BOT, ALICE, Access::Approved).unwrap();
    store.profile(BOT, ALICE, Some("dedicado")).unwrap();
    assert!(store.menu_request(BOT, BOB).is_err());
    store
        .ingest(BOT, &[update(3, ALICE, None, "/new")])
        .unwrap();
    let reset = store.claim(BOT, false).unwrap().unwrap();
    store
        .ready(reset.id, "Nueva conversación", false, true)
        .unwrap();
    let outgoing = store.claim(BOT, true).unwrap().unwrap();
    store.sent(outgoing.id, 999).unwrap();
    let menu = store.menu_request(BOT, ALICE).unwrap();
    assert_eq!(
        menu.channel_key,
        format!("telegram:{BOT}:{ALICE}:{ALICE}:0:{}:dedicado", reset.id)
    );
    assert_eq!(menu.profile_id.as_deref(), Some("dedicado"));
    assert!(store.claim(BOT, true).unwrap().is_none());
    let destination = Destination {
        chat_id: ALICE,
        message_thread_id: None,
        reply_parameters: api::ReplyParameters { message_id: 0 },
    };
    assert_eq!(
        serde_json::to_value(destination).unwrap(),
        json!({"chat_id": ALICE})
    );
    store.access(BOT, ALICE, Access::Blocked).unwrap();
    assert!(store.menu_profile(BOT, ALICE).is_err());
}

#[test]
fn audio_tool_turn_delivers_only_the_final_result_once() {
    let store = setup(Database::memory().unwrap());
    approve(&store);
    store
        .ingest(BOT, &[audio_update(10, ALICE, Some(9), true)])
        .unwrap();
    let presence = gennie_presence::PresenceModule::default();
    store.0.migrate("presence", presence.migrations()).unwrap();
    let journal = presence.conversation_journal(store.0.clone());
    let journal_db = store.0.clone();
    let notices_db = store.0.clone();
    let (progress, progress_ready) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let released = Mutex::new(released);
    let (final_saved, final_ready) = mpsc::channel();
    let (finish, finished) = mpsc::channel();
    let finished = Mutex::new(finished);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let queries = calls.clone();
    let module = Telegram::new(None, |_, _, _, _| unreachable!())
        .with_integration(
            move |request, _| {
                assert!(request.voice_reply);
                journal_db.with_connection(|db| {
                    journal.activate_channel(db, &request.channel_key, "thread")
                })?;
                journal.prepare_user("codex", "thread", &request.text, None)?;
                journal.begin_turn("codex", "thread", "turn")?;
                journal.append_completed_response(
                    "codex",
                    "thread",
                    "turn",
                    Some("progress"),
                    gennie_llm::CompletedResponse {
                        text: "Voy a revisar tus recordatorios.",
                        voice: None,
                        final_only: request.voice_reply,
                    },
                )?;
                progress.send(())?;
                released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3))?;
                queries.fetch_add(1, Ordering::AcqRel);
                journal.append_completed_response(
                    "codex",
                    "thread",
                    "turn",
                    Some("final"),
                    gennie_llm::CompletedResponse {
                        text: "Tienes cita a las ocho.",
                        voice: Some("[warmly] Tienes cita a las ocho."),
                        final_only: request.voice_reply,
                    },
                )?;
                journal.finish_turn_with_result("codex", "thread", "turn", true)?;
                final_saved.send(())?;
                finished
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(3))?;
                Ok("Tienes cita a las ocho.".into())
            },
            move |key, after| {
                Ok(gennie_presence::channels::notices(&notices_db, key, after)?
                    .into_iter()
                    .map(|n| channels::Notice {
                        id: n.id,
                        text: n.text,
                        is_response: n.is_response,
                        spoken: n.spoken,
                        created_at: n.created_at,
                    })
                    .collect())
            },
        )
        .with_audio_transcription(|_, _| Ok("¿Qué recordatorios tengo?".into()))
        .unwrap()
        .with_voice_replies(|text, spoken, _| {
            assert_eq!(text, "Tienes cita a las ocho.");
            assert_eq!(spoken, Some("[warmly] Tienes cita a las ocho."));
            Ok(Some(b"OggS fixture".to_vec()))
        })
        .unwrap();
    let source = module.integration.as_ref().unwrap();
    let api = FakeTelegram {
        download: Some(Arc::new(|_, _| Ok(b"audio".to_vec()))),
        ..Default::default()
    };
    let stop = Arc::new(AtomicBool::new(false));
    let mut generation = None;
    assert!(
        step_integrated(
            &api,
            &store,
            &bot(),
            &stop,
            module.respond.as_ref(),
            Some(source),
            &mut generation
        )
        .unwrap()
    );
    progress_ready.recv_timeout(Duration::from_secs(3)).unwrap();
    store.forward_notices(BOT, source).unwrap();
    let early = store.claim(BOT, true).unwrap();
    release.send(()).unwrap();
    final_ready.recv_timeout(Duration::from_secs(3)).unwrap();
    store.forward_notices(BOT, source).unwrap();
    let before_finish = store.claim(BOT, true).unwrap();
    finish.send(()).unwrap();
    generation.take().unwrap().finish(&store).unwrap();
    assert!(
        before_finish.is_none(),
        "El cursor avanzó mientras seguía activa la entrada de audio"
    );
    assert!(
        early.is_none(),
        "Se encoló un progreso del audio antes del resultado"
    );

    for _ in 0..2 {
        store.forward_notices(BOT, source).unwrap();
        while step_integrated(
            &api,
            &store,
            &bot(),
            &stop,
            module.respond.as_ref(),
            Some(source),
            &mut generation,
        )
        .unwrap()
        {}
    }
    assert_eq!(calls.load(Ordering::Acquire), 1);
    assert!(api.sent.borrow().is_empty());
    let uploads = api.uploads.borrow();
    assert_eq!(uploads.len(), 1);
    assert_eq!(uploads[0].3, attachments::Kind::Voice);
}
