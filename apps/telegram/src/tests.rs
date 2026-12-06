use super::*;
use api::{Destination, Update};
use serde_json::json;
use std::cell::{Cell, RefCell};

const BOT: i64 = 80000000001;
const ALICE: i64 = 90000000001;
const BOB: i64 = 90000000002;

struct FakeTelegram {
    sent: RefCell<Vec<(Destination, String)>>,
    failure: RefCell<Option<Error>>,
    next_id: Cell<i64>,
    created: RefCell<Vec<(i64, String)>>,
}

impl Default for FakeTelegram {
    fn default() -> Self {
        Self {
            sent: RefCell::new(vec![]),
            failure: RefCell::new(None),
            next_id: Cell::new(100),
            created: RefCell::new(vec![]),
        }
    }
}

impl Transport for FakeTelegram {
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
    fn send(&self, destination: &Destination, text: &str) -> std::result::Result<i64, Error> {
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
                update(4, ALICE, Some(5), "/nuevo"),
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
        .ingest(BOT, &[update(6, BOB, Some(74), "/nuevo Trabajo")])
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
