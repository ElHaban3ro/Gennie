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
                let text = message.text.as_deref().map(str::trim).filter(|text| !text.is_empty() && text.len() <= 16_384);
                let text = text.filter(|_| approved);
                let state = if text.is_some() { "queued" } else { "ignored" };
                tx.execute("INSERT OR IGNORE INTO telegram_updates (bot_id,update_id,user_id,chat_id,topic_id,message_id,input,state) VALUES (?,?,?,?,?,?,?,?)",
                    params![bot,id,user.id,message.chat.id,message.message_thread_id.unwrap_or(0),message.message_id,text,state])?;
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
            let job = {
                let mut stmt=tx.prepare(&format!(
                    "SELECT q.id,q.user_id,q.chat_id,q.topic_id,q.message_id,q.{column},u.profile_id FROM telegram_updates q
                     JOIN telegram_users u ON u.bot_id=q.bot_id AND u.user_id=q.user_id AND u.access='approved'
                     WHERE q.bot_id=? AND q.state=? AND q.available_at<=unixepoch()
                     AND NOT EXISTS (SELECT 1 FROM telegram_updates p WHERE p.bot_id=q.bot_id
                        AND p.user_id=q.user_id AND p.chat_id=q.chat_id AND p.topic_id=q.topic_id
                        AND p.id<q.id AND p.state IN ('queued','processing','ready','sending'))
                     ORDER BY q.id LIMIT 1"
                ))?;
                let mut rows=stmt.query_map(params![bot,from], |row|Ok(Job {
                    id:row.get(0)?,user_id:row.get(1)?,chat_id:row.get(2)?,topic_id:row.get(3)?,message_id:row.get(4)?,text:row.get(5)?,profile_id:row.get(6)?,
                }))?;
                rows.next().transpose()?
            };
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
        self.0.with_connection(|db| {
            db.execute("UPDATE telegram_updates SET state='ready',reply=?,remember=?,reset=? WHERE id=? AND state='processing'",params![reply,remember,reset,id])?;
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

    pub fn defer(&self, id: i64, seconds: u64) -> Result<()> {
        self.0.with_connection(|db| {
            db.execute("UPDATE telegram_updates SET state=CASE retry_allowed WHEN 1 THEN 'ready' ELSE 'ignored' END,available_at=unixepoch()+? WHERE id=? AND state='sending'",params![seconds.min(86_400) as i64,id])?;
            Ok(())
        })
    }
}
