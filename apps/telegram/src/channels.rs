//! Adaptación del canal al servicio conversacional y al mismo outbox durable de Telegram.
use super::*;
use gennie_db::params;

fn profile_route(mut key: String, profile: Option<&str>) -> String {
    if let Some(profile) = profile {
        key.push(':');
        key.push_str(profile);
    }
    key
}

#[derive(Clone, Debug)]
pub struct Request {
    pub channel_key: String,
    pub profile_id: Option<String>,
    pub text: String,
    /// ID local del mensaje enviado por Gennie al que se responde.
    pub reply_to: Option<i64>,
    /// Último mensaje del bot visto desde la entrada anterior, sujeto a validación en Presence.
    pub recent_notice: Option<i64>,
    pub images: Vec<String>,
    pub attachment_context: Option<String>,
    pub voice_reply: bool,
}
#[derive(Clone, Debug)]
pub struct Notice {
    pub id: i64,
    pub text: String,
    pub is_response: bool,
    pub spoken: Option<String>,
    pub created_at: String,
}
#[derive(serde::Deserialize, serde::Serialize)]
pub(crate) struct Delivery {
    #[serde(flatten)]
    pub message: formatting::Message,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spoken: Option<String>,
}
type Reply = dyn Fn(&Request, Arc<AtomicBool>) -> Result<String> + Send + Sync;
type Synthesize = dyn Fn(&str, Option<&str>, &AtomicBool) -> Result<Option<Vec<u8>>> + Send + Sync;
type Notices = dyn Fn(&str, i64) -> Result<Vec<Notice>> + Send + Sync;
#[derive(Clone)]
pub(crate) struct Integration {
    pub reply: Arc<Reply>,
    pub notices: Arc<Notices>,
    pub transcribe: Option<Arc<audio::Transcribe>>,
    pub synthesize: Option<Arc<Synthesize>>,
    pub live: Option<Arc<super::live::Integration>>,
    pub media_root: Option<std::path::PathBuf>,
}

pub(crate) struct Generation {
    id: Option<i64>,
    stopping: Arc<AtomicBool>,
    handle: Option<JoinHandle<std::result::Result<Output, String>>>,
}
enum Output {
    Completed,
    InputFailed(String),
}
impl Generation {
    pub fn start(
        id: i64,
        integration: Arc<Integration>,
        mut request: Request,
        audio: Option<audio::Ingress>,
        media: Option<attachments::Ingress>,
    ) -> Result<Self> {
        let stopping = Arc::new(AtomicBool::new(false));
        let signal = stopping.clone();
        let handle = std::thread::Builder::new()
            .name("telegram-conversation".into())
            .spawn(move || {
                if let Some(media) = media
                    && let Err(error) = media.prepare(&mut request, &integration, signal.clone())
                {
                    return Ok(Output::InputFailed(format!(
                        "No pude procesar el adjunto. {error}"
                    )));
                }
                if let Some(audio) = audio {
                    match audio.transcribe(&integration, &request.text, &request.channel_key, signal.clone()) {
                        Ok(prepared) => {
                            request.voice_reply = true;
                            request.text = prepared.text;
                            if let Some(file) = prepared.file {
                                request.attachment_context = Some(serde_json::json!({"files":[{"id":file.id,"name":file.name,"type":file.mime_type,"kind":file.kind,"bytes":file.bytes}]}).to_string());
                            }
                        }
                        Err(message) => return Ok(Output::InputFailed(message)),
                    }
                }
                let text = (integration.reply)(&request, signal).map_err(|e| e.to_string())?;
                if text.trim().is_empty() {
                    return Err("Respuesta vacía".into());
                }
                Ok(Output::Completed)
            })?;
        Ok(Self {
            id: Some(id),
            stopping,
            handle: Some(handle),
        })
    }
    pub fn start_live(
        live: Arc<super::live::Integration>,
        api: &dyn Transport,
        store: &Store,
        bot: i64,
        job: &store::Job,
    ) -> Result<Self> {
        let invite = api
            .live_invitation()
            .ok_or("Telegram no admite la invitación Live")?;
        let request = store.channel_request(bot, job)?;
        let id = job.id;
        let user = job.user_id;
        let route = super::live::Route {
            destination: job.destination(),
            bot,
            user,
        };
        let store = store.clone();
        let stopping = Arc::new(AtomicBool::new(false));
        let signal = stopping.clone();
        let handle = std::thread::Builder::new()
            .name("telegram-live".into())
            .spawn(move || {
                Ok(live
                    .run(&request, invite, route, signal, || {
                        store.approved_profile(bot, user, id)
                    })
                    .map_or_else(Output::InputFailed, |()| Output::Completed))
            })?;
        Ok(Self {
            id: Some(id),
            stopping,
            handle: Some(handle),
        })
    }
    pub fn start_menu(
        live: Arc<super::live::Integration>,
        store: &Store,
        bot: i64,
        offer: super::live::MenuOffer,
    ) -> Result<Self> {
        let store = store.clone();
        let stopping = Arc::new(AtomicBool::new(false));
        let signal = stopping.clone();
        let handle = std::thread::Builder::new()
            .name("telegram-live-menu".into())
            .spawn(move || {
                live.run_menu(&store, bot, offer, signal);
                Ok(Output::Completed)
            })?;
        Ok(Self {
            id: None,
            stopping,
            handle: Some(handle),
        })
    }
    pub fn finished(&self) -> bool {
        self.handle.as_ref().is_some_and(|h| h.is_finished())
    }
    pub fn finish(mut self, store: &Store) -> Result<()> {
        let result = self.handle.take().expect("Generación única").join();
        let Some(id) = self.id else {
            return Ok(());
        };
        match result {
            Ok(Ok(Output::Completed)) => store.0.with_connection(|c| {c.execute("UPDATE telegram_updates SET state='processed' WHERE id=?1 AND state='processing'",[id])?;Ok(())}),
            Ok(Ok(Output::InputFailed(message))) => store.ready(id, &message, false, false),
            _ => store.ready(id,"Gennie no pudo completar la respuesta. Consulta el estado antes de repetir una petición que pueda haber registrado acciones.",false,false),
        }
    }
}
impl Drop for Generation {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
impl Telegram {
    pub fn with_attachment_storage(mut self, root: std::path::PathBuf) -> Result<Self> {
        let integration = self
            .integration
            .as_mut()
            .ok_or("Configura primero la integración conversacional")?;
        Arc::make_mut(integration).media_root = Some(root);
        Ok(self)
    }
    pub fn with_audio_transcription(
        mut self,
        transcribe: impl Fn(&[u8], Arc<AtomicBool>) -> Result<String> + Send + Sync + 'static,
    ) -> Result<Self> {
        let integration = self
            .integration
            .as_mut()
            .ok_or("Configura primero la integración conversacional de Telegram")?;
        Arc::make_mut(integration).transcribe = Some(Arc::new(transcribe));
        Ok(self)
    }
    pub fn with_voice_replies(
        mut self,
        synthesize: impl Fn(&str, Option<&str>, &AtomicBool) -> Result<Option<Vec<u8>>>
        + Send
        + Sync
        + 'static,
    ) -> Result<Self> {
        let integration = self
            .integration
            .as_mut()
            .ok_or("Configura primero la integración conversacional de Telegram")?;
        Arc::make_mut(integration).synthesize = Some(Arc::new(synthesize));
        Ok(self)
    }
    pub fn with_integration(
        mut self,
        reply: impl Fn(&Request, Arc<AtomicBool>) -> Result<String> + Send + Sync + 'static,
        notices: impl Fn(&str, i64) -> Result<Vec<Notice>> + Send + Sync + 'static,
    ) -> Self {
        self.integration = Some(Arc::new(Integration {
            reply: Arc::new(reply),
            notices: Arc::new(notices),
            transcribe: None,
            synthesize: None,
            live: None,
            media_root: None,
        }));
        self
    }
}
impl Store {
    pub(crate) fn menu_request(&self, bot: i64, user: i64) -> Result<Request> {
        self.0.with_connection(|db| {
            let tx = db.transaction()?;
            let profile_id: Option<String> = tx.query_row(
                "SELECT profile_id FROM telegram_users WHERE bot_id=?1 AND user_id=?2 AND access='approved'",
                params![bot, user], |row| row.get(0),
            )?;
            // El menú firmado no identifica un tema. Solo abre el chat privado general.
            let generation: i64 = tx.query_row(
                "SELECT coalesce(max(id),0) FROM telegram_updates WHERE bot_id=?1 AND user_id=?2 AND chat_id=?2 AND topic_id=0 AND reset=1",
                params![bot, user], |row| row.get(0),
            )?;
            let channel_key = profile_route(format!("telegram:{bot}:{user}:{user}:0:{generation}"), profile_id.as_deref());
            // 0 indica que el aviso del chat no responde a un mensaje de Telegram.
            tx.execute("INSERT INTO telegram_channel_routes(channel_key,bot_id,user_id,chat_id,topic_id,reply_to_message_id) VALUES(?1,?2,?3,?3,0,0) ON CONFLICT(channel_key) DO UPDATE SET reply_to_message_id=0", params![channel_key,bot,user])?;
            tx.commit()?;
            Ok(Request { channel_key, profile_id, text: String::new(), reply_to: None, recent_notice: None, images: Vec::new(), attachment_context: None, voice_reply: false })
        })
    }

    pub(crate) fn menu_profile(&self, bot: i64, user: i64) -> Result<Option<String>> {
        self.0.with_connection(|db| {
            Ok(db.query_row(
                "SELECT profile_id FROM telegram_users WHERE bot_id=?1 AND user_id=?2 AND access='approved'",
                params![bot, user], |row| row.get(0),
            )?)
        })
    }

    pub(crate) fn channel_request(&self, bot: i64, job: &store::Job) -> Result<Request> {
        self.0.with_connection(|c| {
            let tx=c.transaction()?;
            let allowed:bool=tx.query_row("SELECT access='approved' FROM telegram_users WHERE bot_id=?1 AND user_id=?2",params![bot,job.user_id],|r|r.get(0))?;
            if !allowed {return Err("El acceso de Telegram fue retirado".into());}
            let generation:i64=tx.query_row("SELECT coalesce(max(id),0) FROM telegram_updates WHERE bot_id=?1 AND user_id=?2 AND chat_id=?3 AND topic_id=?4 AND reset=1 AND id<?5",params![bot,job.user_id,job.chat_id,job.topic_id,job.id],|r|r.get(0))?;
            let key=profile_route(format!("telegram:{bot}:{}:{}:{}:{generation}",job.user_id,job.chat_id,job.topic_id),job.profile_id.as_deref());
            let parent: Option<i64> = tx.query_row(
                "SELECT reply_to_message_id FROM telegram_updates WHERE id=?1",
                [job.id], |r| r.get(0),
            )?;
            let reply_to = if let Some(parent) = parent {
                let mut sent = tx.prepare("SELECT source_message_id FROM telegram_updates
                    WHERE bot_id=?1 AND user_id=?2 AND chat_id=?3 AND topic_id=?4
                    AND output_message_id=?5 AND state='sent' AND source_message_id IS NOT NULL")?;
                sent.query_map(params![bot, job.user_id, job.chat_id, job.topic_id, parent], |r| r.get(0))?
                    .next().transpose()?
            } else {
                None
            };
            let recent_notice = if parent.is_none() && !job.text.trim_start().starts_with('/')
                && tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('telegram_updates') WHERE name='source_message_id')",
                    [], |r| r.get::<_,bool>(0),
                )?
            {
                tx.query_row(
                    "SELECT (SELECT s.source_message_id FROM telegram_updates s
                        WHERE s.bot_id=?1 AND s.user_id=?2 AND s.chat_id=?3 AND s.topic_id=?4
                          AND s.state='sent' AND s.output_message_id<?5
                          AND s.output_message_id>coalesce((SELECT max(i.message_id)
                              FROM telegram_updates i WHERE i.bot_id=?1 AND i.user_id=?2
                                AND i.chat_id=?3 AND i.topic_id=?4 AND i.update_id>0 AND i.message_id<?5),0)
                        ORDER BY s.output_message_id DESC LIMIT 1)",
                    params![bot, job.user_id, job.chat_id, job.topic_id, job.message_id], |r| r.get(0),
                )?
            } else {
                None
            };
            tx.execute("INSERT INTO telegram_channel_routes(channel_key,bot_id,user_id,chat_id,topic_id,reply_to_message_id) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(channel_key) DO UPDATE SET reply_to_message_id=excluded.reply_to_message_id",params![key,bot,job.user_id,job.chat_id,job.topic_id,job.message_id])?;
            tx.commit()?;
            Ok(Request{channel_key:key,profile_id:job.profile_id.clone(),text:job.text.clone(),reply_to,recent_notice,images:vec![],attachment_context:None,voice_reply:false})
        })
    }
    pub(crate) fn forward_notices(&self, bot: i64, integration: &Integration) -> Result<()> {
        let routes = self.0.with_connection(|c| {
            // El cursor espera mientras se decide el resultado del audio. Un aviso posterior
            // podría avanzar su posición más allá de la respuesta antes de que sea publicable.
            let mut q = c.prepare(
                "SELECT r.channel_key,r.last_source_id
                FROM telegram_channel_routes r
                JOIN telegram_users u ON u.bot_id=r.bot_id AND u.user_id=r.user_id
                WHERE r.bot_id=?1 AND u.access='approved'
                  AND NOT EXISTS (
                    SELECT 1 FROM telegram_updates i
                    WHERE i.bot_id=r.bot_id AND i.state='processing' AND i.update_id>0
                      AND i.user_id=r.user_id AND i.chat_id=r.chat_id AND i.topic_id=r.topic_id
                      AND i.message_id=r.reply_to_message_id
                      AND (i.audio_input IS NOT NULL OR i.voice_reply=1)
                  )",
            )?;
            Ok(
                q.query_map([bot], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                    .collect::<std::result::Result<Vec<_>, _>>()?,
            )
        })?;
        for (key, mut after) in routes {
            // Confirma las salidas de la ruta actual antes de que otro ingreso la actualice.
            loop {
                let batch = (integration.notices)(&key, after)?;
                if batch.is_empty() {
                    break;
                }
                for notice in batch {
                    if notice.id <= after || notice.text.trim().is_empty() {
                        return Err("Aviso de canal inválido".into());
                    }
                    let chunks = formatting::Message::render(&notice.text).parts(4000);
                    self.0.with_connection(|c| {
                        let tx=c.transaction()?;
                        let legacy_sent:bool=if notice.is_response {
                            tx.query_row("SELECT EXISTS(SELECT 1 FROM telegram_channel_routes r JOIN telegram_updates q ON q.bot_id=r.bot_id AND q.user_id=r.user_id AND q.chat_id=r.chat_id AND q.topic_id=r.topic_id WHERE r.channel_key=?1 AND ?2<=r.legacy_inline_before AND q.update_id>0 AND q.state IN ('ready','sending','sent','uncertain','failed') AND q.remember=1 AND q.created_at<=?2 AND instr(q.reply,?3)>0)",params![key,notice.created_at,notice.text],|r|r.get(0))?
                        } else {false};
                        for (part,message) in chunks.iter().enumerate().filter(|_|!legacy_sent) {
                            let formatted=serde_json::to_string(&Delivery {
                                message: message.clone(),
                                spoken: (notice.is_response && chunks.len() == 1)
                                    .then(|| notice.spoken.clone()).flatten(),
                            })?;
                            let next:i64=tx.query_row("SELECT min(coalesce((SELECT min(update_id) FROM telegram_updates WHERE bot_id=?1),0),0)",[bot],|r|r.get(0))?;
                            let update=next.checked_sub(1).ok_or("Referencia de salida agotada")?;
                            tx.execute("INSERT OR IGNORE INTO telegram_updates(bot_id,update_id,user_id,chat_id,topic_id,reply_to_message_id,reply,state,source_message_id,source_part,formatted_reply,voice_reply)
                             SELECT r.bot_id,?2,r.user_id,r.chat_id,r.topic_id,
                                CASE WHEN ?7 THEN r.reply_to_message_id ELSE 0 END,?3,'ready',?4,?5,?6,
                                ?7 AND EXISTS(SELECT 1 FROM telegram_updates i
                                    WHERE i.bot_id=r.bot_id AND i.user_id=r.user_id AND i.chat_id=r.chat_id
                                      AND i.topic_id=r.topic_id AND i.message_id=r.reply_to_message_id
                                      AND i.update_id>0 AND i.voice_reply=1 AND i.state IN ('processing','processed','failed'))
                                   AND NOT EXISTS(SELECT 1 FROM telegram_updates a
                                    WHERE a.bot_id=r.bot_id AND a.user_id=r.user_id AND a.chat_id=r.chat_id
                                      AND a.topic_id=r.topic_id AND a.reply_to_message_id=r.reply_to_message_id
                                      AND a.attachment_id IS NOT NULL)
                             FROM telegram_channel_routes r JOIN telegram_users u ON u.bot_id=r.bot_id AND u.user_id=r.user_id
                             WHERE r.channel_key=?1 AND u.access='approved'",params![key,update,message.text,notice.id,i64::try_from(part)?,formatted,notice.is_response])?;
                        }
                        tx.execute("UPDATE telegram_updates SET delivery_selected=1 WHERE bot_id=?1 AND source_message_id=?2 AND state='ready'",params![bot,notice.id])?;
                        tx.execute("UPDATE telegram_channel_routes SET last_source_id=max(last_source_id,?2) WHERE channel_key=?1",params![key,notice.id])?;
                        tx.commit()?;Ok(())
                    })?;
                    after = notice.id;
                }
            }
        }
        Ok(())
    }
}
