use super::*;
use gennie_core::AppModule;
use gennie_llm::delegation::{Kind, State, Update};

#[test]
fn start_questions_and_finish_are_selected_without_streaming_background_progress() {
    let db = Database::memory().unwrap();
    let module = crate::PresenceModule::default();
    db.migrate("presence", module.migrations()).unwrap();
    let j = module.conversation_journal(db.clone());
    db.with_connection(|c| {
        j.activate_channel(c, "telegram:test", "thread")?;
        Ok(())
    })
    .unwrap();
    j.prepare_user("codex", "thread", "Revisa mis mensajes a las ocho", None)
        .unwrap();
    j.begin_turn("codex", "thread", "start").unwrap();
    j.append_response(
        "codex",
        "thread",
        "start",
        Some("commentary"),
        "Voy a revisar las herramientas",
    )
    .unwrap();
    assert!(notices(&db, "telegram:test", 0).unwrap().is_empty());
    j.append_response(
        "codex",
        "thread",
        "start",
        Some("final"),
        "Trabajo iniciado. Te aviso al terminar.",
    )
    .unwrap();
    j.finish_turn_with_result("codex", "thread", "start", true)
        .unwrap();
    let initial = notices(&db, "telegram:test", 0).unwrap();
    assert_eq!(initial.len(), 1);
    let first = initial[0].id;
    let id = crate::history::conversation_for_thread(&db, "thread").unwrap();
    let origin = crate::delegation::origin(&db, id).unwrap().unwrap();
    let mut update = Update {
        event_key: "build:7:1".into(),
        delegation_id: "build:7".into(),
        request_id: "request".into(),
        origin,
        source_id: "plugin_builder".into(),
        job_id: 7,
        plugin_id: "fixture".into(),
        display_name: "Prueba".into(),
        objective: "Revisar los mensajes".into(),
        sequence: 1,
        state: State::Running,
        kind: Kind::Progress,
        detail: "Un avance técnico".into(),
    };
    for sequence in 1..=10 {
        update.sequence = sequence;
        update.event_key = format!("build:7:{sequence}");
        db.with_connection(|c| {
            j.deliver_delegation(c, &update, &format!("Avance {sequence}"))?;
            Ok(())
        })
        .unwrap();
    }
    assert!(notices(&db, "telegram:test", first).unwrap().is_empty());
    j.prepare_user("codex", "thread", "¿Seguís trabajando?", None)
        .unwrap();
    j.begin_turn("codex", "thread", "question").unwrap();
    j.append_response(
        "codex",
        "thread",
        "question",
        Some("answer"),
        "Sí, el constructor sigue trabajando.",
    )
    .unwrap();
    j.finish_turn_with_result("codex", "thread", "question", true)
        .unwrap();
    let answer = notices(&db, "telegram:test", first).unwrap();
    assert_eq!(answer.len(), 1);
    assert!(answer[0].text.contains("sigue trabajando"));
    update.sequence = 11;
    update.event_key = "build:7:11".into();
    update.state = State::Completed;
    update.kind = Kind::Status;
    db.with_connection(|c| {
        j.deliver_delegation(c, &update, "Trabajo finalizado y programación confirmada.")?;
        Ok(())
    })
    .unwrap();
    let end = notices(&db, "telegram:test", answer[0].id).unwrap();
    assert_eq!(end.len(), 1);
    assert!(end[0].text.contains("finalizado"));
    assert_eq!(notices(&db, "telegram:test", 0).unwrap().len(), 3);
}

#[test]
fn unique_channel_binding_preserves_the_original_file_recipient() {
    let db = Database::memory().unwrap();
    let module = crate::PresenceModule::default();
    db.migrate("presence", module.migrations()).unwrap();
    let journal = module.conversation_journal(db.clone());
    db.with_connection(|c| {
        journal.activate_channel(c, "channel-a", "thread")?;
        Ok(())
    })
    .unwrap();
    assert_eq!(
        key_for_thread(&db, "thread").unwrap().as_deref(),
        Some("channel-a")
    );
    assert!(
        db.with_connection(|c| journal.activate_channel(c, "channel-b", "thread"))
            .is_err()
    );
    assert_eq!(
        key_for_thread(&db, "thread").unwrap().as_deref(),
        Some("channel-a")
    );
}
