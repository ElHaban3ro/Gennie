//! Hilos de otros canales: comparten diario y herramientas, sin cambiar el chat local activo.
use gennie_core::Result;
use gennie_db::{Database, SqliteConnection, params};

fn validate(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 200 || key.chars().any(char::is_control) {
        return Err("Origen de canal inválido".into());
    }
    Ok(())
}
pub(crate) fn thread(db: &Database, key: &str) -> Result<Option<String>> {
    validate(key)?;
    db.with_connection(|c| {
        let mut q=c.prepare("SELECT c.provider_thread_id FROM presence_channel_conversations r JOIN presence_conversations c ON c.id=r.conversation_id WHERE r.channel_key=?1")?;
        Ok(q.query_map([key],|r|r.get(0))?.next().transpose()?)
    })
}
pub(crate) fn activate(c: &SqliteConnection, key: &str, thread: &str) -> Result<()> {
    activate_for(c, crate::assistants::DEFAULT_ASSISTANT_ID, key, thread)
}

pub(crate) fn activate_for(
    c: &SqliteConnection,
    assistant: &str,
    key: &str,
    thread: &str,
) -> Result<()> {
    validate(key)?;
    let id = crate::assistants::ensure_session(c, assistant, "codex", thread, "Chat externo")?;
    // Una sesión eliminada solo puede reanudarse desde su canal original.
    let available: bool = c.query_row(
        "SELECT (deleted=0 OR EXISTS(SELECT 1 FROM presence_channel_conversations r
         WHERE r.conversation_id=?1 AND r.channel_key=?2))
         AND NOT EXISTS(SELECT 1 FROM presence_current_conversation a WHERE a.conversation_id=?1)
         FROM presence_conversations WHERE id=?1",
        params![id, key],
        |r| r.get(0),
    )?;
    if !available {
        return Err("El hilo no está disponible para este canal".into());
    }
    c.execute("INSERT INTO presence_channel_conversations(channel_key,conversation_id) VALUES(?1,?2) ON CONFLICT(channel_key) DO NOTHING",params![key,id])?;
    let bound: i64 = c.query_row(
        "SELECT conversation_id FROM presence_channel_conversations WHERE channel_key=?1",
        [key],
        |r| r.get(0),
    )?;
    if bound != id {
        return Err("El canal pertenece a otro hilo; no se sustituye su contexto".into());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub id: i64,
    pub text: String,
    pub is_response: bool,
    pub spoken: Option<String>,
    pub created_at: String,
}
/// Mensajes completos confirmados de este canal, incluidos respuestas y avisos; no expone otros chats.
pub fn notices(db: &Database, key: &str, after: i64) -> Result<Vec<Notice>> {
    validate(key)?;
    db.with_connection(|c| {
        let mut q=c.prepare(
            "SELECT h.id,h.text,(h.provider_turn_id IS NOT NULL),h.created_at,h.channel_spoken_reply
             FROM presence_channel_conversations r
             JOIN presence_conversations c ON c.id=r.conversation_id
             JOIN presence_history h ON h.conversation_id=c.id
             WHERE r.channel_key=?1 AND c.deleted=0 AND h.id>?2
               AND h.speaker='assistant' AND h.interruption IS NULL
               AND (
                   h.live_channel_reply=1
                   OR EXISTS(SELECT 1 FROM presence_turn_outputs o WHERE o.message_id=h.id)
                   OR EXISTS(SELECT 1 FROM presence_execution_messages e WHERE e.message_id=h.id)
                   OR EXISTS(SELECT 1 FROM presence_delegation_messages d
                             WHERE d.message_id=h.id AND d.state IN ('completed','blocked','waiting_user','interrupted','cancelled'))
               )
             ORDER BY h.id LIMIT 32"
        )?;
        Ok(q.query_map(params![key,after],|r|Ok(Notice{id:r.get(0)?,text:r.get(1)?,is_response:r.get(2)?,created_at:r.get(3)?,spoken:r.get(4)?}))?.collect::<std::result::Result<Vec<_>,_>>()?)
    })
}

pub(crate) fn complete_turn(db: &Database, provider: &str, thread: &str, turn: &str) -> Result<()> {
    db.with_connection(|c| {
        c.execute("INSERT INTO presence_turn_outputs(conversation_id,provider_turn_id,message_id) SELECT c.id,?3,max(h.id) FROM presence_conversations c JOIN presence_history h ON h.conversation_id=c.id WHERE c.provider=?1 AND c.provider_thread_id=?2 AND c.deleted=0 AND h.provider_turn_id=?3 AND h.speaker='assistant' AND h.interruption IS NULL GROUP BY c.id ON CONFLICT(conversation_id,provider_turn_id) DO NOTHING",params![provider,thread,turn])?;Ok(())
    })
}

/// Origen externo de un hilo comprobado; no activa otra conversación.
pub fn key_for_thread(db: &Database, thread: &str) -> Result<Option<String>> {
    db.with_connection(|c| {
        let mut q=c.prepare("SELECT r.channel_key FROM presence_channel_conversations r JOIN presence_conversations c ON c.id=r.conversation_id WHERE c.provider='codex' AND c.provider_thread_id=?1 AND c.deleted=0")?;
        Ok(q.query_map([thread],|r|r.get::<_,String>(0))?.next().transpose()?)
    })
}

/// Valida la cita explícita del canal para el perfil vigente, incluso tras abrir otro hilo.
pub fn reply_source(db: &Database, assistant: &str, source: i64) -> Result<Option<i64>> {
    visible_source(db, assistant, source, false)
}

/// Una continuación implícita solo cita una pregunta de vencimiento atribuida al asistente.
pub fn follow_up_source(db: &Database, assistant: &str, source: i64) -> Result<Option<i64>> {
    visible_source(db, assistant, source, true)
}

fn visible_source(
    db: &Database,
    assistant: &str,
    source: i64,
    deadline_question: bool,
) -> Result<Option<i64>> {
    db.with_connection(|c| {
        let exists: bool = c.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM presence_history h
                JOIN presence_conversations s ON s.id=h.conversation_id AND s.deleted=0
                JOIN presence_assistant_conversations a ON a.conversation_id=s.id
                JOIN presence_channel_conversations r ON r.conversation_id=s.id
                WHERE h.id=?1 AND h.speaker='assistant' AND a.assistant_id=?2
                    AND (NOT ?3 OR EXISTS(SELECT 1 FROM presence_execution_messages e
                        WHERE e.message_id=h.id
                          AND json_extract(e.reference,'$.novelty.kind')='deadline'
                          AND json_extract(e.reference,'$.novelty.asked')=1)))",
            params![source, assistant, deadline_question],
            |row| row.get(0),
        )?;
        Ok(exists.then_some(source))
    })
}

#[cfg(test)]
#[path = "channels_tests.rs"]
mod tests;
