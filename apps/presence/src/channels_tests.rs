use super::*;
use gennie_core::AppModule;
use gennie_llm::delegation::{Kind, State, Update};

#[test]
fn channel_reply_cites_an_earlier_generation_without_reactivating_it() {
    let db = Database::memory().unwrap();
    let module = crate::PresenceModule::default();
    db.migrate("presence", module.migrations()).unwrap();
    let journal = module.conversation_journal(db.clone());
    db.with_connection(|c| {
        journal.activate_channel(c, "telegram:old", "old")?;
        journal.activate_channel(c, "telegram:new", "new")?;
        Ok(())
    })
    .unwrap();
    let old = crate::history::conversation_for_thread(&db, "old").unwrap();
    let update = gennie_llm::notices::Update {
        template: None,
        event_key: "assignment-execution:12".into(),
        origin: journal.delegation_origin(old).unwrap().unwrap(),
        reference: gennie_llm::notices::Reference {
            novelty: None,
            assignment_id: 7,
            instance_id: "a".repeat(32),
            policy_id: "fixture".into(),
            policy_revision: 1,
            run_id: 12,
            state: "succeeded".into(),
        },
        title: "Informes pendientes".into(),
        scheduled_at: "2026-12-09T13:00:00Z".into(),
        state: "succeeded".into(),
        code: "reported_success".into(),
        observation: None,
        observation_truncated: false,
        guidance: None,
    };
    assert!(
        db.with_connection(|c| journal.deliver_execution_notice(
            c,
            &update,
            "¿Terminaste el informe?"
        ))
        .unwrap()
    );
    let source = notices(&db, "telegram:old", 0).unwrap()[0].id;
    assert_eq!(follow_up_source(&db, "gennie", source).unwrap(), None);
    assert_eq!(reply_source(&db, "otro_asistente", source).unwrap(), None);
    let source = reply_source(&db, "gennie", source).unwrap();
    let prepared = journal
        .prepare_user("codex", "new", "Sí, ya lo hice", source)
        .unwrap();
    assert_eq!(prepared.quote.unwrap().text, "¿Terminaste el informe?");
    assert!(prepared.context.is_none());
    assert_eq!(thread(&db, "telegram:old").unwrap().as_deref(), Some("old"));
    assert_eq!(thread(&db, "telegram:new").unwrap().as_deref(), Some("new"));

    let mut deadline = update;
    deadline.event_key = "assignment-local:deadline:4".into();
    deadline.reference.novelty = Some(gennie_llm::notices::Novelty {
        kind: "deadline".into(),
        id: 4,
        asked: true,
    });
    deadline.template = Some("¿Pudiste renovar el permiso?".into());
    assert!(
        db.with_connection(|c| journal.deliver_execution_notice(
            c,
            &deadline,
            deadline.template.as_deref().unwrap()
        ))
        .unwrap()
    );
    let source = notices(&db, "telegram:old", 0).unwrap()[1].id;
    assert_eq!(
        follow_up_source(&db, "otro_asistente", source).unwrap(),
        None
    );
    assert_eq!(
        follow_up_source(&db, "gennie", source).unwrap(),
        Some(source)
    );
    let prepared = journal
        .prepare_user("codex", "new", "Sí, ya lo hice", Some(source))
        .unwrap();
    assert_eq!(prepared.quote.unwrap().text, "¿Pudiste renovar el permiso?");
    assert!(prepared.context.is_none());
}

#[test]
fn conversational_replies_are_selected_without_streaming_background_progress() {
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
    let intermediate = notices(&db, "telegram:test", 0).unwrap();
    assert_eq!(intermediate.len(), 1);
    assert_eq!(intermediate[0].text, "Voy a revisar las herramientas");
    j.append_completed_response(
        "codex",
        "thread",
        "start",
        Some("final"),
        gennie_llm::CompletedResponse {
            text: "Trabajo iniciado. Te aviso al terminar.",
            voice: Some("[warmly] Ya empecé. Te aviso cuando termine."),
            final_only: false,
        },
    )
    .unwrap();
    j.finish_turn_with_result("codex", "thread", "start", true)
        .unwrap();
    let initial = notices(&db, "telegram:test", intermediate[0].id).unwrap();
    assert_eq!(initial.len(), 1);
    assert_eq!(initial[0].text, "Trabajo iniciado. Te aviso al terminar.");
    assert_eq!(intermediate[0].spoken, None);
    assert_eq!(
        initial[0].spoken.as_deref(),
        Some("[warmly] Ya empecé. Te aviso cuando termine.")
    );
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
    assert_eq!(notices(&db, "telegram:test", 0).unwrap().len(), 4);
}

#[test]
fn upgrade_preserves_historical_delivery_selection_and_ignores_interrupted_fragments() {
    let db = Database::memory().unwrap();
    let module = crate::PresenceModule::default();
    db.migrate("presence", &module.migrations()[..22]).unwrap();
    let journal = module.conversation_journal(db.clone());
    db.with_connection(|c| {
        journal.activate_channel(c, "telegram:test", "thread")?;
        c.execute(
            "INSERT INTO presence_history(conversation_id,speaker,text,provider_turn_id)
             VALUES (1,'assistant','Mensaje intermedio antiguo','old'),
                    (1,'assistant','Respuesta final antigua','old')",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    journal
        .finish_turn_with_result("codex", "thread", "old", true)
        .unwrap();
    db.migrate("presence", module.migrations()).unwrap();
    let old = notices(&db, "telegram:test", 0).unwrap();
    assert_eq!(old.len(), 1);
    assert_eq!(old[0].text, "Respuesta final antigua");

    journal
        .prepare_user("codex", "thread", "Consulta nueva", None)
        .unwrap();
    journal.begin_turn("codex", "thread", "new").unwrap();
    journal
        .append_response(
            "codex",
            "thread",
            "new",
            Some("first"),
            "Mensaje intermedio nuevo",
        )
        .unwrap();
    journal
        .append_interrupted_response(
            "codex",
            "thread",
            "new",
            Some("partial"),
            "Fragmento incompleto",
            gennie_llm::ReplyInterruption::Failed,
        )
        .unwrap();
    journal
        .finish_turn_with_result("codex", "thread", "new", false)
        .unwrap();
    let new = notices(&db, "telegram:test", old[0].id).unwrap();
    assert_eq!(new.len(), 1);
    assert_eq!(new[0].text, "Mensaje intermedio nuevo");
    assert!(notices(&db, "telegram:test", new[0].id).unwrap().is_empty());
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
