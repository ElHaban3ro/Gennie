//! Paginación acotada de mensajes entre sesiones de un mismo ámbito.
use gennie_core::Result;
use gennie_db::{Database, SqliteConnection, params};

pub const DEFAULT_ASSISTANT_ID: &str = "gennie";
const MAX_PAGE_SESSIONS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub created_at: String,
    pub message_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatEntry {
    pub interruption: Option<gennie_llm::ReplyInterruption>,
    pub id: i64,
    pub conversation_id: i64,
    pub session_started_at: String,
    pub starts_session: bool,
    pub external_channel: bool,
    pub quote: Option<crate::replies::StoredQuote>,
    pub tools: Vec<crate::tool_evidence::StoredToolUse>,
    pub delegation: Option<crate::delegation::MessageDelegation>,
    pub execution: Option<gennie_llm::notices::Reference>,
    pub speaker: String,
    pub text: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Orden de presentación: del más antiguo al más reciente dentro de la página.
    pub messages: Vec<ChatEntry>,
    /// Cursor exclusivo anterior al primer mensaje; None significa fin del historial.
    pub before: Option<Cursor>,
}

// Vincula solo una sesión recién creada. Al reanudar exige el mismo propietario.
pub(crate) fn ensure_session(
    c: &SqliteConnection,
    assistant: &str,
    provider: &str,
    thread: &str,
    title: &str,
) -> Result<i64> {
    let created = c.execute(
        "INSERT INTO presence_conversations(provider,provider_thread_id,title)
         VALUES(?1,?2,?3) ON CONFLICT(provider,provider_thread_id) DO NOTHING",
        params![provider, thread, title],
    )?;
    if created == 1 && assistant != DEFAULT_ASSISTANT_ID {
        let id = c.last_insert_rowid();
        c.execute(
            "INSERT INTO presence_history_scopes(id) VALUES(?1) ON CONFLICT DO NOTHING",
            [assistant],
        )?;
        c.execute(
            "UPDATE presence_assistant_conversations SET assistant_id=?1 WHERE conversation_id=?2",
            params![assistant, id],
        )?;
    }
    c.query_row(
        "SELECT s.id FROM presence_conversations s
         JOIN presence_assistant_conversations a ON a.conversation_id=s.id
         WHERE s.provider=?1 AND s.provider_thread_id=?2 AND a.assistant_id=?3",
        params![provider, thread, assistant],
        |r| r.get(0),
    )
    .map_err(Into::into)
}

#[derive(Debug)]
pub struct ActiveSession {
    pub id: i64,
    pub started_at: String,
    pub deleted: bool,
    pub empty: bool,
}

pub fn active_session(db: &Database, assistant: &str) -> Result<Option<ActiveSession>> {
    db.with_connection(|c| {
        let mut query = c.prepare(
            "SELECT s.id,s.created_at,s.deleted,
                    NOT EXISTS(SELECT 1 FROM presence_history h WHERE h.conversation_id=s.id)
             FROM presence_current_conversation a JOIN presence_conversations s ON s.id=a.conversation_id
             WHERE a.assistant_id=?1",
        )?;
        Ok(query.query_map([assistant], |r| Ok(ActiveSession {
            id: r.get(0)?, started_at: r.get(1)?, deleted: r.get(2)?, empty: r.get(3)?,
        }))?.next().transpose()?)
    })
}

pub fn latest_activity(db: &Database) -> Result<Vec<(String, String, String)>> {
    db.with_connection(|c| {
        let mut query = c.prepare(
            "SELECT scope.id,h.created_at,substr(h.text,1,512)
             FROM presence_history_scopes scope JOIN presence_history h ON h.id=(
                 SELECT h.id FROM presence_assistant_conversations a
                 JOIN presence_conversations s ON s.id=a.conversation_id AND s.deleted=0
                 JOIN presence_history h ON h.conversation_id=s.id WHERE a.assistant_id=scope.id
                 ORDER BY h.created_at DESC,h.id DESC LIMIT 1
             )",
        )?;
        Ok(query
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<std::result::Result<_, _>>()?)
    })
}

pub fn active_sessions(db: &Database) -> Result<Vec<(String, ActiveSession)>> {
    db.with_connection(|c| {
        let mut query = c.prepare(
            "SELECT a.assistant_id,s.id,s.created_at,s.deleted,
                    NOT EXISTS(SELECT 1 FROM presence_history h WHERE h.conversation_id=s.id)
             FROM presence_current_conversation a JOIN presence_conversations s ON s.id=a.conversation_id",
        )?;
        Ok(query.query_map([], |r| Ok((r.get(0)?, ActiveSession {
            id: r.get(1)?, started_at: r.get(2)?, deleted: r.get(3)?, empty: r.get(4)?,
        })))?.collect::<std::result::Result<_, _>>()?)
    })
}

/// Presupuesto en caracteres Unicode, mensajes y hasta tres sesiones distintas,
/// independiente del contexto de inferencia.
/// El primer mensaje se incluye íntegro aunque exceda el presupuesto para garantizar avance.
pub fn page(
    db: &Database,
    assistant_id: &str,
    before: Option<&Cursor>,
    max_messages: usize,
    max_characters: usize,
) -> Result<Page> {
    let recognized = assistant_id == DEFAULT_ASSISTANT_ID
        || db.with_connection(|c| {
            Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM presence_assistant_conversations WHERE assistant_id=?1)",
            [assistant_id],
            |row| row.get::<_, bool>(0),
        )?)
        })?;
    if !recognized {
        return Err("El ámbito de historial ya no está disponible".into());
    }
    page_for_employee(db, assistant_id, before, max_messages, max_characters)
}

/// El coordinador ya comprobó la identidad en el catálogo de empleados.
/// Un empleado nuevo puede abrir su historial antes de tener sesiones guardadas.
pub fn page_for_employee(
    db: &Database,
    assistant_id: &str,
    before: Option<&Cursor>,
    max_messages: usize,
    max_characters: usize,
) -> Result<Page> {
    if !(1..=200).contains(&max_messages) || !(1..=100_000).contains(&max_characters) {
        return Err("Límites de historial inválidos".into());
    }
    db.with_connection(|c| {
        if let Some(cursor) = before {
            let valid:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM presence_history h JOIN presence_assistant_conversations a ON a.conversation_id=h.conversation_id JOIN presence_conversations s ON s.id=h.conversation_id WHERE a.assistant_id=?1 AND s.deleted=0 AND h.id=?2 AND h.created_at=?3)",params![assistant_id,cursor.message_id,cursor.created_at],|r|r.get(0))?;
            if !valid {return Err("La referencia de historial ya no está disponible; recarga el chat".into());}
        }
        let mut statement = c.prepare("SELECT h.id,h.conversation_id,h.speaker,h.text,h.created_at,s.created_at,h.id=(SELECT min(first.id) FROM presence_history first WHERE first.conversation_id=h.conversation_id),r.source_message_id,r.speaker,r.text,r.quoted_created_at,r.truncated,h.interruption,EXISTS(SELECT 1 FROM presence_channel_conversations route WHERE route.conversation_id=s.id) FROM presence_history h LEFT JOIN presence_message_replies r ON r.message_id=h.id JOIN presence_assistant_conversations a ON a.conversation_id=h.conversation_id JOIN presence_conversations s ON s.id=h.conversation_id WHERE a.assistant_id=?1 AND s.deleted=0 AND (?2 IS NULL OR (h.created_at,h.id)<(?2,?3)) ORDER BY h.created_at DESC,h.id DESC LIMIT ?4")?;
        let mut rows=statement.query(params![assistant_id,before.map(|v|v.created_at.as_str()),before.map(|v|v.message_id),max_messages as i64+1])?;
        let mut messages:Vec<ChatEntry>=Vec::new();
        let mut sessions=Vec::with_capacity(MAX_PAGE_SESSIONS);
        let mut characters=0usize;
        let mut has_more=false;
        while let Some(row)=rows.next()? {
            if messages.len()==max_messages {has_more=true;break;}
            let conversation_id:i64=row.get(1)?;
            let new_session=!sessions.contains(&conversation_id);
            if new_session && sessions.len()==MAX_PAGE_SESSIONS {has_more=true;break;}
            let text:String=row.get(3)?;
            let quote=match row.get::<_,Option<String>>(8)? {
                Some(speaker)=>Some(crate::replies::StoredQuote{source_message_id:row.get(7)?,speaker,text:row.get(9)?,created_at:row.get(10)?,truncated:row.get(11)?}),
                None=>None,
            };
            let tools=crate::tool_evidence::load(c,row.get(0)?)?;
            let delegation=crate::delegation::load(c,row.get(0)?)?;
            let execution=crate::execution_notices::load(c,row.get(0)?)?;
            let count=execution.as_ref().map_or(0,|e|e.characters())+text.chars().count()+quote.as_ref().map_or(0,|q|q.text.chars().count())+tools.iter().map(|u|u.characters()).sum::<usize>()+delegation.as_ref().map_or(0,|d|d.plugin_id.chars().count()+d.job_id.to_string().len()+d.source_sequence.to_string().len());
            if !messages.is_empty() && characters.saturating_add(count)>max_characters {has_more=true;break;}
            characters=characters.saturating_add(count);
            if new_session {sessions.push(conversation_id);}
            messages.push(ChatEntry{interruption:row.get::<_,Option<String>>(12)?.as_deref().map(gennie_llm::ReplyInterruption::parse).transpose()?,id:row.get(0)?,conversation_id,session_started_at:row.get(5)?,starts_session:row.get(6)?,external_channel:row.get(13)?,quote,tools,delegation,execution,speaker:row.get(2)?,text,created_at:row.get(4)?});
        }
        let before=if has_more {messages.last().map(|m| Cursor {created_at:m.created_at.clone(),message_id:m.id})} else {None};
        messages.reverse();
        Ok(Page {messages,before})
    })
}

#[cfg(test)]
mod tests;
