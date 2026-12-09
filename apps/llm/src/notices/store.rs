use super::*;
use gennie_db::params;
use gennie_employees as employees;
use serde_json::Value;
#[derive(Clone)]
pub(crate) struct Store(pub Database);
impl Store {
    pub(super) fn revoke_ready(&self, update: &Update) -> Result<()> {
        let reason = guidance::Decision::revoked().reason;
        self.0.with_connection(|c| {c.execute("UPDATE llm_execution_notices SET state='discarded',notice_action='record',notice_reason=?2,rendered_text=NULL,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE event_key=?1 AND state='ready'",params![update.event_key,reason])?;Ok(())})
    }
    #[cfg(test)]
    pub(crate) fn accept(&self, update: &Update) -> Result<()> {
        self.accept_when(update, |_| Ok(true)).map(|_| ())
    }

    pub(crate) fn accept_when(
        &self,
        update: &Update,
        permitted: impl FnOnce(&gennie_db::SqliteConnection) -> Result<bool>,
    ) -> Result<bool> {
        update.validate()?;
        if update.template.is_some() {
            return Err("El texto fijo anterior solo admite consultar su recibo".into());
        }
        if update.is_escalation() && update.observation.is_none() {
            return Err("Faltan los datos del escalamiento".into());
        }
        let document = serde_json::to_string(update)?;
        // La FK histórica identifica al servicio que procesa el inbox. El documento conserva el asistente emisor.
        let inbox_owner = employees::Role::Bot.id();
        self.0.with_connection(|c| {
            let tx=c.transaction()?;
            if !permitted(&tx)? { return Ok(false); }
            let existing={let mut q=tx.prepare("SELECT document FROM llm_execution_notices WHERE event_key=?1")?;q.query_map([&update.event_key],|r|r.get::<_,String>(0))?.next().transpose()?};
            if let Some(existing)=existing {
                if existing == document || (update.is_escalation() && existing == escalation_reference(update)?) {
                    tx.commit()?;
                    return Ok(true);
                }
                return Err("El aviso ya pertenece a otro resultado u origen".into());
            }
            let count:i64=tx.query_row("SELECT (SELECT count(*) FROM llm_execution_notices WHERE state IN ('pending','rendering','ready'))+(SELECT count(*) FROM llm_delegation_updates WHERE state IN ('pending','rendering','ready'))",[],|r|r.get(0))?;
            if count>=512 {return Err("Hay demasiados avisos pendientes del bot".into());}
            tx.execute("INSERT INTO llm_execution_notices(event_key,bot_id,document) VALUES(?1,?2,?3)",params![update.event_key,inbox_owner,document])?;
            tx.commit()?;Ok(true)
        })
    }
    pub(crate) fn legacy_template_receipt(&self, update: &Update) -> Result<bool> {
        update.validate()?;
        let expected = serde_json::to_string(update)?;
        self.0.with_connection(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM llm_execution_notices WHERE event_key=?1
                    AND document=?2 AND state='delivered')",
                params![update.event_key, expected],
                |r| r.get(0),
            )?)
        })
    }
    pub(crate) fn recover(&self) -> Result<()> {
        self.0.with_connection(|c| {
            let tx=c.transaction()?;
            tx.execute("UPDATE llm_execution_notices SET state='discarded',notice_action='record',failure_code='interrupted',rendered_text=NULL,
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE state='rendering' AND json_extract(document,'$.code')='monitoring_escalated'",[])?;
            tx.execute("UPDATE llm_execution_notices SET state='discarded',notice_action='record',notice_reason='La valoración se interrumpió. Se conserva el resultado sin repetir la consulta o enviar un aviso contextual.',guide_state=CASE WHEN guide_state='reserved' THEN 'interrupted' ELSE guide_state END,rendered_text=NULL,failure_code='interrupted',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE state='rendering' AND json_extract(document,'$.guidance') IS NOT NULL AND json_extract(document,'$.state')='succeeded'",[])?;
            tx.execute("UPDATE llm_execution_notices SET state='pending',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
                WHERE state='rendering' AND json_extract(document,'$.code') IN ('monitoring_deadline_draft','monitoring_local_draft') AND render_attempted_at IS NULL",[])?;
            tx.execute("UPDATE llm_execution_notices SET state='ready',rendered_text=NULL,failure_code='interrupted',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE state='rendering'",[])?;
            tx.commit()?;Ok(())
        })
    }
    pub(crate) fn next(&self) -> Result<Option<(Update, bool)>> {
        self.0.with_connection(|c| {
            let tx=c.transaction()?;
            let row={let mut q=tx.prepare("SELECT document,state FROM llm_execution_notices WHERE state IN ('pending','ready') ORDER BY created_at,event_key LIMIT 1")?;q.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?.next().transpose()?};
            let result=if let Some((text,state))=row {
                let update:Update=serde_json::from_str(&text)?;
                if state=="pending" {
                    // El contexto de escalamiento solo vive en el buzón hasta la reserva del intento.
                    let retained = if update.is_escalation() { escalation_reference(&update)? } else { text };
                    tx.execute("UPDATE llm_execution_notices SET state='rendering',document=?2,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE event_key=?1",
                        params![update.event_key,retained])?;
                }
                Some((update,state=="ready"))
            }else{None};
            tx.commit()?;Ok(result)
        })
    }
    pub(crate) fn reserve(&self, update: &Update, bot: &employees::Profile) -> Result<()> {
        self.reserve_when(update, bot, |_| Ok(true)).map(|_| ())
    }
    pub(super) fn reserve_when(
        &self,
        update: &Update,
        bot: &employees::Profile,
        permitted: impl FnOnce(&gennie_db::SqliteConnection) -> Result<bool>,
    ) -> Result<bool> {
        let config=json!({"provider":bot.provider,"model":bot.model,"effort":bot.effort,"capabilities":[],"turn_timeout_seconds":delegation::TURN_TIMEOUT_SECONDS,"contextual_output":true}).to_string();
        self.0.with_connection(|c| {
            let tx = c.transaction()?;
            let accepted = permitted(&tx)?;
            if accepted && tx.execute("UPDATE llm_execution_notices SET bot_revision=?2,render_config=?3,render_attempted_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE event_key=?1 AND state='rendering' AND render_attempted_at IS NULL",params![update.event_key,bot.revision,config])?!=1 {return Err("No se pudo reservar la redacción del resultado".into());}
            tx.commit()?;
            Ok(accepted)
        })
    }
    pub(crate) fn ready(
        &self,
        update: &Update,
        text: &str,
        revision: i64,
        failure: Option<&str>,
        duration: Option<i64>,
        usage: &crate::codex::ReportedTokens,
    ) -> Result<()> {
        self.record_draft(update, Some(text), Some(revision), failure, duration, usage)
    }
    pub(super) fn record_draft(
        &self,
        update: &Update,
        text: Option<&str>,
        revision: Option<i64>,
        failure: Option<&str>,
        duration: Option<i64>,
        usage: &crate::codex::ReportedTokens,
    ) -> Result<()> {
        self.record_draft_with_reason(update, text, revision, duration, usage, (failure, None))
    }

    pub(super) fn record_draft_with_reason(
        &self,
        update: &Update,
        text: Option<&str>,
        revision: Option<i64>,
        duration: Option<i64>,
        usage: &crate::codex::ReportedTokens,
        (failure, reason): (Option<&str>, Option<&str>),
    ) -> Result<()> {
        let usage = (usage.input.is_some() || usage.output.is_some())
            .then(|| serde_json::to_string(usage))
            .transpose()?;
        self.0.with_connection(|c| {
            if c.execute("UPDATE llm_execution_notices SET state='ready',notice_action=CASE WHEN ?2 IS NOT NULL THEN 'notify' ELSE 'record' END,
                guide_state=CASE WHEN json_extract(document,'$.guidance') IS NOT NULL THEN 'bypassed' ELSE guide_state END,
                rendered_text=?2,bot_revision=?3,failure_code=?4,render_duration_ms=?5,render_usage=?6,
                notice_reason=coalesce(?8,CASE WHEN ?7 AND ?4='render_failed' THEN 'El hallazgo quedó en Actividad porque falló la redacción.' ELSE notice_reason END),
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE event_key=?1 AND state='rendering'",
                params![update.event_key,text,revision,failure,duration,usage,update.is_local_draft(),reason])?!=1 {
                return Err("El aviso ya no está en preparación".into());
            }
            Ok(())
        })
    }
    pub(crate) fn deliver(&self, update: &Update, journal: &dyn ConversationJournal) -> Result<()> {
        self.deliver_when(update, journal, |_| Ok(true))
    }

    pub(crate) fn deliver_when(
        &self,
        update: &Update,
        journal: &dyn ConversationJournal,
        permitted: impl FnOnce(&gennie_db::SqliteConnection) -> Result<bool>,
    ) -> Result<()> {
        self.deliver_with_receipt(update, journal, permitted, |_, _| Ok(()))
    }

    pub(super) fn deliver_with_receipt(
        &self,
        update: &Update,
        journal: &dyn ConversationJournal,
        permitted: impl FnOnce(&gennie_db::SqliteConnection) -> Result<bool>,
        receipt: impl FnOnce(&gennie_db::SqliteConnection, bool) -> Result<()>,
    ) -> Result<()> {
        let changed=self.0.with_connection(|c| {
            let tx=c.transaction()?;
            let (state,text,failed,contextual):(String,Option<String>,bool,bool)=tx.query_row(
                "SELECT state,rendered_text,failure_code IS NOT NULL,coalesce(json_extract(render_config,'$.contextual_output')=1,0)
                    FROM llm_execution_notices WHERE event_key=?1", [&update.event_key], |r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
            if state!="ready" {return Ok(false);}
            let allowed = text.is_some()
                && !failed
                && (!(update.is_escalation() || update.guidance.is_some()) || contextual)
                && permitted(&tx)?;
            let delivered = if allowed {
                journal.deliver_execution_notice(&tx,update,text.as_deref().ok_or("Falta el aviso redactado")?)?
            } else {
                false
            };
            if !allowed {
                tx.execute("UPDATE llm_execution_notices SET state='discarded',notice_action='record',rendered_text=NULL,
                    notice_reason=CASE WHEN ?2 THEN 'La autorización del aviso dejó de estar vigente.' ELSE notice_reason END,
                    updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE event_key=?1",params![update.event_key,text.is_some() && !failed && contextual])?;
            } else {
                tx.execute("UPDATE llm_execution_notices SET state=?2,
                    notice_reason=CASE WHEN ?2='discarded' THEN 'El chat de destino dejó de estar disponible.' ELSE notice_reason END,
                    updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE event_key=?1",params![update.event_key,if delivered{"delivered"}else{"discarded"}])?;
            }
            receipt(&tx, delivered)?;
            tx.commit()?;Ok(delivered)
        })?;
        if changed {
            journal.committed();
        }
        Ok(())
    }

    pub(super) fn was_rendered_by_model(&self, update: &Update) -> Result<bool> {
        self.0.with_connection(|c| {
            Ok(c.query_row(
            "SELECT render_attempted_at IS NOT NULL FROM llm_execution_notices WHERE event_key=?1",
            [&update.event_key], |row| row.get(0),
        )?)
        })
    }
    pub(super) fn contextual_draft_authorized(&self, update: &Update) -> Result<bool> {
        self.0
            .with_connection(|c| contextual_draft_authorized(c, &update.event_key))
    }

    pub(super) fn reserve_contextual_draft(
        &self,
        update: &Update,
        bot: &employees::Profile,
    ) -> Result<bool> {
        self.reserve_when(update, bot, |c| {
            contextual_draft_authorized(c, &update.event_key)
        })
    }
    pub(crate) fn discard(&self, update: &Update) -> Result<()> {
        self.0.with_connection(|c| {c.execute("UPDATE llm_execution_notices SET state='discarded',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE event_key=?1 AND state IN ('rendering','ready')",[&update.event_key])?;Ok(())})
    }

    pub(super) fn record_undrafted_opportunity(
        &self,
        update: &Update,
        attempted: bool,
        reason: &str,
        duration: Option<i64>,
        usage: &crate::codex::ReportedTokens,
    ) -> Result<()> {
        let usage = (usage.input.is_some() || usage.output.is_some())
            .then(|| serde_json::to_string(usage))
            .transpose()?;
        self.0.with_connection(|c| {
            if c.execute(
                "UPDATE llm_execution_notices SET state='discarded',notice_action='record',
                notice_reason=?2,failure_code=?3,render_duration_ms=?4,render_usage=?5,
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
                WHERE event_key=?1 AND state='rendering'",
                params![
                    update.event_key,
                    reason,
                    attempted.then_some("render_failed"),
                    duration,
                    usage
                ],
            )? != 1
            {
                return Err("La oportunidad ya no está en preparación".into());
            }
            Ok(())
        })
    }
}

fn contextual_draft_authorized(c: &gennie_db::SqliteConnection, event: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT guide_state='ready' AND coalesce(json_extract(guide_advice,'$.choice'),'record')<>'record'
         FROM llm_execution_notices WHERE event_key=?1",
        [event],
        |row| row.get(0),
    )?)
}

fn escalation_reference(update: &Update) -> Result<String> {
    let mut retained = update.clone();
    retained.observation = None;
    Ok(serde_json::to_string(&retained)?)
}

impl Store {
    pub(super) fn reserve_guide(
        &self,
        update: &Update,
        guide: &guidance::GuideInvocation,
    ) -> Result<()> {
        if guide.revision <= 0
            || guide.model.is_empty()
            || guide.model.len() > 200
            || guide.model.chars().any(char::is_control)
        {
            return Err("Configuración de guía inválida".into());
        }
        let config=json!({"model":guide.model,"revision":guide.revision,"provider":guide.provider,"tools":[],"timeout_seconds":30}).to_string();
        self.0.with_connection(|c| {if c.execute("UPDATE llm_execution_notices SET guide_state='reserved',guide_config=?2,guide_attempted_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE event_key=?1 AND state='rendering' AND guide_attempted_at IS NULL",params![update.event_key,config])?!=1 {return Err("La valoración ya fue reservada".into());}Ok(())})
    }
    pub(super) fn guide_unavailable(&self, update: &Update) -> Result<()> {
        self.0.with_connection(|c| {c.execute("UPDATE llm_execution_notices SET guide_state='unavailable' WHERE event_key=?1 AND state='rendering' AND guide_attempted_at IS NULL",[&update.event_key])?;Ok(())})
    }
    pub(super) fn finish_guide(
        &self,
        update: &Update,
        advice: Option<&serde_json::Value>,
        duration: i64,
    ) -> Result<()> {
        self.0.with_connection(|c| {if c.execute("UPDATE llm_execution_notices SET guide_state=?2,guide_advice=?3,guide_duration_ms=?4 WHERE event_key=?1 AND state='rendering' AND guide_state='reserved'",params![update.event_key,if advice.is_some(){"ready"}else{"failed"},advice.map(serde_json::to_string).transpose()?,duration])?!=1 {return Err("La valoración ya no está activa".into());}Ok(())})
    }
    pub(super) fn decide(
        &self,
        update: &Update,
        decision: &guidance::Decision,
        failure: Option<&str>,
        draft: Option<(i64, crate::codex::ReportedTokens)>,
    ) -> Result<()> {
        let action = serde_json::to_value(decision.action)?;
        let action = action.as_str().ok_or("Decisión no válida")?;
        let state = if decision.action == guidance::Action::Record {
            "discarded"
        } else {
            "ready"
        };
        let duration = draft.as_ref().map(|(duration, _)| *duration);
        let usage = draft
            .as_ref()
            .map(|(_, usage)| usage)
            .filter(|usage| usage.input.is_some() || usage.output.is_some())
            .map(serde_json::to_string)
            .transpose()?;
        self.0.with_connection(|c| {
            if draft.is_some() && !contextual_draft_authorized(c, &update.event_key)? {
                return Err("Falta la decisión positiva que autorizó la redacción".into());
            }
            if c.execute("UPDATE llm_execution_notices SET state=?2,notice_action=?3,notice_reason=?4,
                rendered_text=?5,failure_code=?6,follow_up_root_run_id=?7,
                render_duration_ms=?8,render_usage=?9,
                guide_state=CASE WHEN guide_state='reserved' THEN 'interrupted' ELSE guide_state END,
                updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE event_key=?1 AND state='rendering'",
                params![update.event_key,state,action,decision.reason,decision.message,failure,decision.follow_up_to,duration,usage])? != 1 {
                    return Err("La decisión de aviso ya no está activa".into());
            }
            Ok(())
        })
    }
    pub(super) fn previous_decisions(&self, update: &Update) -> Result<Vec<serde_json::Value>> {
        self.0.with_connection(|c| {
            let mut q=c.prepare("SELECT document,notice_action,notice_reason,rendered_text FROM llm_execution_notices WHERE json_extract(document,'$.reference.policy_id')=?1 AND json_extract(document,'$.reference.policy_revision')=?2 AND json_extract(document,'$.origin.conversation_id')=?3 AND json_extract(document,'$.origin.epoch')=?4 AND json_extract(document,'$.reference.run_id')<?5 AND json_extract(document,'$.origin.provider_thread') IS ?6 AND json_extract(document,'$.origin.bot_id')=?7 AND json_extract(document,'$.guidance') IS NOT NULL AND notice_action IS NOT NULL ORDER BY json_extract(document,'$.reference.run_id') DESC LIMIT 3")?;
            let rows=q.query_map(params![update.reference.policy_id,update.reference.policy_revision,update.origin.conversation_id,update.origin.epoch,update.reference.run_id,update.origin.provider_thread,update.origin.bot_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,Option<String>>(3)?)))?.collect::<std::result::Result<Vec<_>,_>>()?;
            let mut result=Vec::new();let mut remaining=8000usize;
            for (text,action,reason,message) in rows {
                let prior:Update=serde_json::from_str(&text)?;
                let observation_truncated=prior.observation_truncated||prior.observation.as_ref().is_some_and(|s|s.chars().count()>2000);
                let observation=prior.observation.map(|s|s.chars().take(2000).collect::<String>());
                let item=json!({"scheduled_at":prior.scheduled_at,"observation":observation,"observation_truncated":observation_truncated,"action":action,"reason":reason,"message":message});
                let count=item.to_string().chars().count();if count>remaining {break;}remaining-=count;result.push(item);
            }
            result.reverse();Ok(result)
        })
    }
    pub(super) fn previous_interventions(
        &self,
        update: &Update,
    ) -> Result<Vec<guidance::Intervention>> {
        let interval_seconds = update
            .guidance
            .as_ref()
            .and_then(|guidance| guidance.recontact_interval_minutes)
            .map(|minutes| i64::from(minutes) * 60);
        self.0.with_connection(|c| {
            let mut query = c.prepare(
                "WITH delivered AS (
                 SELECT json_extract(document,'$.reference.run_id') AS run_id,updated_at,notice_action,rendered_text,
                    json_extract(guide_advice,'$.subject') AS subject,
                    coalesce(follow_up_root_run_id,json_extract(document,'$.reference.run_id')) AS root_run_id
                 FROM llm_execution_notices
                 WHERE json_extract(document,'$.reference.policy_id')=?1
                   AND json_extract(document,'$.reference.policy_revision')=?2
                   AND json_extract(document,'$.origin.conversation_id')=?3
                   AND json_extract(document,'$.origin.epoch')=?4
                   AND json_extract(document,'$.reference.run_id')<?5
                   AND json_extract(document,'$.origin.provider_thread') IS ?6
                   AND json_extract(document,'$.origin.bot_id')=?7
                   AND json_type(document,'$.guidance')='object'
                   AND json_extract(document,'$.state')='succeeded'
                   AND state='delivered' AND (failure_code IS NULL OR failure_code='render_failed')
                   AND notice_action IN ('ask','notify','offer_help')
                   AND rendered_text IS NOT NULL
                 ORDER BY updated_at DESC,run_id DESC LIMIT 6
                 )
                 SELECT run_id,updated_at,notice_action,rendered_text,
                    CASE WHEN ?9 IS NOT NULL THEN coalesce(
                        unixepoch(?8)-max(unixepoch(updated_at)) OVER (PARTITION BY root_run_id)>=?9,0) END,
                    root_run_id,subject FROM delivered
                 ORDER BY updated_at DESC,run_id DESC",
            )?;
            let rows = query.query_map(params![update.reference.policy_id, update.reference.policy_revision,
                update.origin.conversation_id, update.origin.epoch, update.reference.run_id, update.origin.provider_thread,
                update.origin.bot_id, update.scheduled_at, interval_seconds], |row| {
                let message: String = row.get(3)?;
                Ok(guidance::Intervention {
                    run_id: row.get(0)?,
                    delivered_at: row.get(1)?,
                    action: row.get(2)?,
                    subject: row.get::<_, Option<String>>(6)?.or_else(|| guidance::legacy_subject(&message)),
                    message: message.chars().take(1200).collect(),
                    can_follow_up: row.get(4)?,
                    root_run_id: row.get(5)?,
                })
            })?.collect::<std::result::Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub(super) fn recent_notice_wording(&self, update: &Update) -> Result<Vec<String>> {
        self.0.with_connection(|c| {
            let mut query = c.prepare(
                "SELECT rendered_text FROM llm_execution_notices
                 WHERE event_key<>?1 AND state='delivered'
                   AND json_extract(document,'$.code') IN ('monitoring_deadline_draft','monitoring_local_draft')
                   AND json_extract(document,'$.reference.policy_id')=?2
                   AND json_extract(document,'$.reference.policy_revision')=?3
                   AND json_extract(document,'$.reference.instance_id')=?4
                   AND json_extract(document,'$.origin.conversation_id')=?5
                   AND json_extract(document,'$.origin.epoch')=?6
                   AND json_extract(document,'$.origin.provider_thread') IS ?7
                   AND json_extract(document,'$.origin.bot_id')=?8
                   AND failure_code IS NULL AND rendered_text IS NOT NULL
                 ORDER BY updated_at DESC,event_key DESC LIMIT 3",
            )?;
            let rows = query.query_map(
                params![
                    update.event_key,
                    update.reference.policy_id,
                    update.reference.policy_revision,
                    update.reference.instance_id,
                    update.origin.conversation_id,
                    update.origin.epoch,
                    update.origin.provider_thread,
                    update.origin.bot_id,
                ],
                |row| row.get::<_, String>(0),
            )?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        })
    }

    pub(super) fn contextual_usage_totals(&self) -> Result<Value> {
        self.0.with_connection(|c| Ok(c.query_row(
            "WITH contextual AS (
                SELECT guide_attempted_at,guide_advice,render_attempted_at,render_usage
                FROM llm_execution_notices WHERE json_type(document,'$.guidance')='object'
                    OR json_extract(document,'$.code') IN ('monitoring_deadline_draft','monitoring_local_draft')
             ), calls AS (
                 SELECT json_extract(guide_advice,'$.input_tokens') AS input,
                        json_extract(guide_advice,'$.output_tokens') AS output,
                        json_extract(guide_advice,'$.cost_reported') AS reported,
                        json_extract(guide_advice,'$.cost_estimated') AS estimated
                 FROM contextual WHERE guide_attempted_at IS NOT NULL
                 UNION ALL
                 SELECT json_extract(render_usage,'$.input_tokens'),json_extract(render_usage,'$.output_tokens'),NULL,NULL
                 FROM contextual WHERE render_attempted_at IS NOT NULL
             )
             SELECT count(*),sum(input),sum(output),
                count(CASE WHEN input IS NULL OR output IS NULL THEN 1 END),
                sum(coalesce(reported,estimated)),count(CASE WHEN coalesce(reported,estimated) IS NULL THEN 1 END),
                count(CASE WHEN reported IS NULL AND estimated IS NOT NULL THEN 1 END)
             FROM calls", [], |r| Ok(json!({
                "calls":r.get::<_,i64>(0)?,"input_tokens":r.get::<_,Option<i64>>(1)?,
                "output_tokens":r.get::<_,Option<i64>>(2)?,"missing_tokens":r.get::<_,i64>(3)?,
                "cost_usd":r.get::<_,Option<f64>>(4)?,"missing_cost":r.get::<_,i64>(5)?,
                "estimated_calls":r.get::<_,i64>(6)?,
             })))?))
    }

    pub(crate) fn decision_details(&self, event: &str) -> Result<Option<serde_json::Value>> {
        self.0.with_connection(|c| {
            let mut q=c.prepare("SELECT state,guide_state,guide_config,guide_advice,guide_duration_ms,notice_action,notice_reason,failure_code,render_duration_ms,bot_revision,render_usage,render_attempted_at IS NOT NULL,guide_attempted_at IS NOT NULL FROM llm_execution_notices WHERE event_key=?1")?;
            q.query_map([event],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,Option<String>>(3)?,r.get::<_,Option<i64>>(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,Option<String>>(6)?,r.get::<_,Option<String>>(7)?,r.get::<_,Option<i64>>(8)?,r.get::<_,Option<i64>>(9)?,r.get::<_,Option<String>>(10)?,r.get::<_,bool>(11)?,r.get::<_,bool>(12)?)))?.next().transpose()?.map(|(state,guide_state,config,advice,guide_duration,action,reason,failure,bot_duration,bot_revision,render_usage,render_attempted,guide_attempted)|{
                Ok(json!({"state":state,"guide_state":guide_state,"guide_configuration":config.map(|s|serde_json::from_str::<serde_json::Value>(&s)).transpose()?,"guide_advice":advice.map(|s|serde_json::from_str::<serde_json::Value>(&s)).transpose()?,"guide_duration_ms":guide_duration,"action":action,"reason":reason,"failure_code":failure,"bot_duration_ms":bot_duration,"bot_revision":bot_revision,"render_usage":render_usage.map(|s|serde_json::from_str::<Value>(&s)).transpose()?,"render_attempted":render_attempted,"guide_attempted":guide_attempted}))
            }).transpose()
        })
    }
}
