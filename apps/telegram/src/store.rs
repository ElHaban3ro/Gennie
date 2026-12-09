use crate::{
    Access, Account,
    api::{Destination, ReplyParameters, Update},
};
use gennie_core::Result;
use gennie_db::{Database, params};
use serde::Serialize;

#[derive(Clone)]
pub(crate) struct Store(pub Database);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Exchange {
    pub user: String,
    pub assistant: String,
}

#[derive(Debug)]
pub(crate) struct Job {
    pub id: i64,
    pub user_id: i64,
    pub chat_id: i64,
    pub topic_id: i64,
    pub message_id: i64,
    pub text: String,
    pub profile_id: Option<String>,
    pub formatted_reply: Option<String>,
    pub audio_input: Option<String>,
    pub media_input: Option<String>,
    pub attachment_id: Option<i64>,
    pub voice_reply: bool,
}
impl Job {
    pub fn destination(&self) -> Destination {
        Destination {
            chat_id: self.chat_id,
            message_thread_id: (self.topic_id != 0).then_some(self.topic_id),
            reply_parameters: ReplyParameters {
                message_id: self.message_id,
            },
        }
    }
}

impl Store {
    pub fn recover(&self, bot: i64) -> Result<()> {
        self.0.with_connection(|db| {
            db.execute("UPDATE telegram_updates SET state=CASE state WHEN 'sending' THEN 'uncertain' ELSE 'failed' END WHERE bot_id=? AND state IN ('sending','processing')", [bot])?;
            Ok(())
        })
    }

    pub fn ingest(&self, bot: i64, updates: &[Update]) -> Result<Option<i64>> {
        self.0.with_connection(|db| {
            let tx = db.transaction()?;
            let mut latest = None;
            let mut ordered: Vec<_> = updates.iter().collect();
            ordered.sort_unstable_by_key(|update| update.update_id);
            for update in ordered {
                let id = update.update_id;
                let next = id.checked_add(1).filter(|_| id > 0).ok_or("Identidad de actualización inválida")?;
                latest = Some(latest.map_or(next, |old: i64| old.max(next)));
                let already_seen: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM telegram_updates WHERE bot_id=? AND update_id=?)",
                    params![bot,id], |row| row.get(0),
                )?;
                if already_seen { continue; }
                let message = update.message.as_ref().filter(|m| m.chat.kind == "private" &&
                    m.chat.id > 0 && m.message_id > 0 && m.sender_chat.is_none() &&
                    m.business_connection_id.is_none() && m.message_thread_id.is_none_or(|t| t > 0) &&
                    (!m.is_topic_message || m.message_thread_id.is_some()));
                let from = message.and_then(|m| m.from.as_ref()).filter(|u| !u.is_bot && u.id > 0);
                let (Some(message), Some(user)) = (message, from) else {
                    tx.execute("INSERT OR IGNORE INTO telegram_updates (bot_id,update_id,state) VALUES(?,?,'ignored')", params![bot,id])?;
                    continue;
                };
                let name: String = format!("{} {}",user.first_name,user.last_name.as_deref().unwrap_or_default())
                    .trim().chars().filter(|c| !c.is_control()).take(140).collect();
                let username: Option<String> = user.username.as_ref().map(|u|u.chars().filter(|c| !c.is_control()).take(64).collect());
                tx.execute("INSERT INTO telegram_users (bot_id,user_id,name,username) VALUES (?,?,?,?) ON CONFLICT(bot_id,user_id) DO UPDATE SET name=excluded.name,username=excluded.username",params![bot,user.id,name,username])?;
                let approved: bool = tx.query_row("SELECT access='approved' FROM telegram_users WHERE bot_id=? AND user_id=?",params![bot,user.id], |r|r.get(0))?;
                let audio = message.voice.as_ref().or(message.audio.as_ref());
                let audio = audio.filter(|_| approved).map(serde_json::to_string).transpose()?;
                let media=crate::attachments::incoming(message);
                let media=if approved && !media.is_empty() {Some(serde_json::to_string(&media)?)}else{None};
                let text = if audio.is_some() || media.is_some() { Some(message.caption.as_deref().unwrap_or_default()) } else { message.text.as_deref() };
                let text = text.filter(|text| (audio.is_some() || media.is_some() || !text.trim().is_empty()) && text.len() <= 16_384);
                let text = text.filter(|_| approved);
                let state = if text.is_some() { "queued" } else { "ignored" };
                let reply_to = text.and_then(|_| message.extra.get("reply_to_message"))
                    .and_then(|parent| parent["message_id"].as_i64()).filter(|id| *id > 0);
                tx.execute("INSERT OR IGNORE INTO telegram_updates (bot_id,update_id,user_id,chat_id,topic_id,message_id,input,state,reply_to_message_id) VALUES (?,?,?,?,?,?,?,?,?)",
                    params![bot,id,user.id,message.chat.id,message.message_thread_id.unwrap_or(0),message.message_id,text,state,reply_to])?;
                if let Some(media)=media {
                    tx.execute("UPDATE telegram_updates SET media_input=?1 WHERE bot_id=?2 AND update_id=?3",params![media,bot,id])?;
                    if let Some(group)=message.extra.get("media_group_id").and_then(|v|v.as_str()) {
                        tx.execute("UPDATE telegram_updates SET available_at=unixepoch()+2 WHERE bot_id=?1 AND user_id=?2 AND chat_id=?3 AND topic_id=?4 AND state='queued' AND json_extract(media_input,'$.data.media_group_id')=?5",params![bot,user.id,message.chat.id,message.message_thread_id.unwrap_or(0),group])?;
                    }
                }
                if let Some(audio) = audio {
                    tx.execute("UPDATE telegram_updates SET audio_input=? WHERE bot_id=? AND update_id=?",params![audio,bot,id])?;
                }
            }
            tx.commit()?;
            Ok(latest)
        })
    }

    pub fn accounts(&self, bot: i64) -> Result<Vec<Account>> {
        self.0.with_connection(|db| {
            let mut statement=db.prepare("SELECT user_id,name,username,access,profile_id FROM telegram_users WHERE bot_id=? ORDER BY CASE access WHEN 'pending' THEN 0 WHEN 'approved' THEN 1 ELSE 2 END,user_id")?;
            let rows=statement.query_map([bot], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get::<_,String>(3)?,r.get(4)?)))?;
            rows.map(|row| {
                let (user_id,name,username,access,profile_id)=row?;
                Ok(Account { user_id,name,username,profile_id,access:Access::parse(&access)? })
            }).collect()
        })
    }

    pub fn uncertain(&self, bot: i64) -> Result<u32> {
        self.0.with_connection(|db| {
            Ok(db.query_row(
                "SELECT count(*) FROM telegram_updates WHERE bot_id=? AND state='uncertain'",
                [bot],
                |r| r.get(0),
            )?)
        })
    }

    pub fn access(&self, bot: i64, user: i64, access: Access) -> Result<()> {
        self.0.with_connection(|db| {
            let tx=db.transaction()?;
            if tx.execute("UPDATE telegram_users SET access=? WHERE bot_id=? AND user_id=?",params![access.sql(),bot,user])? != 1 {
                return Err("Telegram no conoce a ese usuario".into());
            }
            if access != Access::Approved {
                tx.execute("UPDATE telegram_updates SET retry_allowed=0 WHERE bot_id=? AND user_id=? AND state='sending'",params![bot,user])?;
                tx.execute("UPDATE telegram_updates SET state='ignored',input=NULL,reply=NULL WHERE bot_id=? AND user_id=? AND state IN ('queued','processing','ready')",params![bot,user])?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn profile_in_use(&self, id: &str) -> Result<bool> {
        self.0.with_connection(|db| {
            Ok(db.query_row(
                "SELECT EXISTS(SELECT 1 FROM telegram_users WHERE profile_id=?1)",
                [id],
                |row| row.get(0),
            )?)
        })
    }

    pub fn profile(&self, bot: i64, user: i64, profile_id: Option<&str>) -> Result<()> {
        self.0.with_connection(|db| {
            if db.execute("UPDATE telegram_users SET profile_id=? WHERE bot_id=? AND user_id=? AND access='approved'", params![profile_id,bot,user])? != 1 {
                return Err("El perfil solo se puede asignar a un usuario aprobado".into());
            }
            Ok(())
        })
    }

    pub fn claim(&self, bot: i64, sending: bool) -> Result<Option<Job>> {
        let (from, to, column) = if sending {
            ("ready", "sending", "reply")
        } else {
            ("queued", "processing", "input")
        };
        self.0.with_connection(|db| {
            let tx=db.transaction()?;
            let mut job = {
                let mut stmt=tx.prepare(&format!(
                    "SELECT q.id,q.user_id,q.chat_id,q.topic_id,coalesce(q.message_id,q.reply_to_message_id),q.{column},u.profile_id,q.formatted_reply,q.audio_input,q.media_input,q.attachment_id,q.voice_reply FROM telegram_updates q
                     JOIN telegram_users u ON u.bot_id=q.bot_id AND u.user_id=q.user_id AND u.access='approved'
                     WHERE q.bot_id=? AND q.state=? AND q.available_at<=unixepoch() AND q.delivery_selected=1
                     AND NOT EXISTS (SELECT 1 FROM telegram_updates p WHERE p.bot_id=q.bot_id
                        AND p.user_id=q.user_id AND p.chat_id=q.chat_id AND p.topic_id=q.topic_id
                        AND p.id<q.id AND ((p.state IN ('ready','sending') AND p.delivery_selected=1) OR (q.update_id>=0 AND p.state IN ('queued','processing'))))
                     ORDER BY q.id LIMIT 1"
                ))?;
                let mut rows=stmt.query_map(params![bot,from], |row|Ok(Job {
                    id:row.get(0)?,user_id:row.get(1)?,chat_id:row.get(2)?,topic_id:row.get(3)?,message_id:row.get(4)?,text:row.get(5)?,profile_id:row.get(6)?,formatted_reply:row.get(7)?,audio_input:row.get(8)?,media_input:row.get(9)?,attachment_id:row.get(10)?,voice_reply:row.get(11)?,
                }))?;
                rows.next().transpose()?
            };
            if !sending && let Some(job)=job.as_mut() && let Some(media)=job.media_input.as_deref() {
                let mut combined:crate::attachments::Incoming=serde_json::from_str(media)?;
                if let Some(group)=combined.data.get("media_group_id").and_then(|v|v.as_str()).map(str::to_owned) {
                    let siblings={let mut q=tx.prepare("SELECT id,input,media_input FROM telegram_updates WHERE bot_id=?1 AND user_id=?2 AND chat_id=?3 AND topic_id=?4 AND state='queued' AND id<>?5 AND json_extract(media_input,'$.data.media_group_id')=?6 ORDER BY id LIMIT 9")?;
                        q.query_map(params![bot,job.user_id,job.chat_id,job.topic_id,job.id,group],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))?.collect::<std::result::Result<Vec<_>,_>>()?};
                    for (id,caption,media) in siblings {
                        let sibling:crate::attachments::Incoming=serde_json::from_str(&media)?;combined.files.extend(sibling.files);
                        if !caption.trim().is_empty(){if !job.text.is_empty(){job.text.push_str("\n\n");}job.text.push_str(&caption);}
                        tx.execute("UPDATE telegram_updates SET state='processed' WHERE id=?1 AND state='queued'",[id])?;
                    }
                    job.media_input=Some(serde_json::to_string(&combined)?);
                }
            }
            if let Some(job)=&job {
                tx.execute("UPDATE telegram_updates SET state=? WHERE id=?",params![to,job.id])?;
            }
            tx.commit()?;
            Ok(job)
        })
    }

    pub fn history(&self, bot: i64, job: &Job) -> Result<Vec<Exchange>> {
        self.0.with_connection(|db| {
            let mut statement=db.prepare(
                "SELECT input,reply FROM telegram_updates
                 WHERE bot_id=?1 AND user_id=?2 AND chat_id=?3 AND topic_id=?4 AND id<?5 AND state='sent' AND remember=1
                 AND id>coalesce((SELECT max(id) FROM telegram_updates WHERE bot_id=?1 AND user_id=?2
                                  AND chat_id=?3 AND topic_id=?4 AND id<?5 AND reset=1),0)
                 ORDER BY id DESC LIMIT 12"
            )?;
            let rows=statement.query_map(params![bot,job.user_id,job.chat_id,job.topic_id,job.id],
                |row|Ok(Exchange {user:row.get(0)?,assistant:row.get(1)?}))?;
            let mut budget=24_000usize;
            let mut history=Vec::new();
            for row in rows {
                let exchange=row?;
                let bytes=exchange.user.len()+exchange.assistant.len();
                if bytes>budget { break; }
                budget-=bytes;
                history.push(exchange);
            }
            history.reverse();
            Ok(history)
        })
    }

    pub fn ready(&self, id: i64, reply: &str, remember: bool, reset: bool) -> Result<()> {
        let formatted =
            serde_json::to_string(&crate::formatting::Message::render(reply).bounded())?;
        self.0.with_connection(|db| {
            db.execute("UPDATE telegram_updates SET state='ready',reply=?,remember=?,reset=?,formatted_reply=? WHERE id=? AND state='processing'",params![reply,remember,reset,formatted,id])?;
            Ok(())
        })
    }

    pub fn sent(&self, id: i64, message: i64) -> Result<()> {
        self.0.with_connection(|db| {
            db.execute("UPDATE telegram_updates SET state='sent',output_message_id=? WHERE id=? AND state='sending'",params![message,id])?;
            Ok(())
        })
    }

    pub fn failed(&self, id: i64, uncertain: bool) -> Result<()> {
        self.0.with_connection(|db| {
            db.execute(
                "UPDATE telegram_updates SET state=? WHERE id=? AND state='sending'",
                params![if uncertain { "uncertain" } else { "failed" }, id],
            )?;
            Ok(())
        })
    }

    pub fn delivery_allowed(&self, id: i64) -> Result<bool> {
        self.0.with_connection(|db| {
            Ok(db.query_row(
                "SELECT retry_allowed FROM telegram_updates WHERE id=?1 AND state='sending'",
                [id],
                |row| row.get(0),
            )?)
        })
    }

    pub fn defer(&self, id: i64, seconds: u64) -> Result<()> {
        self.0.with_connection(|db| {
            db.execute("UPDATE telegram_updates SET state=CASE retry_allowed WHEN 1 THEN 'ready' ELSE 'ignored' END,available_at=unixepoch()+? WHERE id=? AND state='sending'",params![seconds.min(86_400) as i64,id])?;
            Ok(())
        })
    }
}

impl Store {
    pub(crate) fn audio_allowed(&self, bot: i64, user: i64, id: i64) -> Result<()> {
        self.approved_profile(bot, user, id).map(|_| ())
    }
    pub(crate) fn approved_profile(&self, bot: i64, user: i64, id: i64) -> Result<Option<String>> {
        self.0.with_connection(|db| {
            let mut q = db.prepare("SELECT u.profile_id FROM telegram_updates q JOIN telegram_users u ON u.bot_id=q.bot_id AND u.user_id=q.user_id WHERE q.id=?1 AND q.bot_id=?2 AND q.user_id=?3 AND q.state='processing' AND u.access='approved'")?;
            let mut rows = q.query(params![id, bot, user])?;
            let row = rows.next()?.ok_or("El acceso al chat fue retirado o la petición terminó")?;
            Ok(row.get(0)?)
        })
    }
    pub(crate) fn save_transcript(&self, bot: i64, user: i64, id: i64, text: &str) -> Result<()> {
        self.0.with_connection(|db| {
            if db.execute("UPDATE telegram_updates SET input=?1,audio_input=NULL,voice_reply=1 WHERE id=?2 AND bot_id=?3 AND user_id=?4 AND state='processing' AND EXISTS(SELECT 1 FROM telegram_users WHERE bot_id=?3 AND user_id=?4 AND access='approved')",params![text,id,bot,user])? != 1 { return Err("El audio ya no está autorizado".into()); }
            Ok(())
        })
    }
}
