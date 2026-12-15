//! Outbox de hechos de ejecución; el bot decide su redacción y posee la entrega al chat.
pub use super::templates::{
    draft_handoff, draft_notice, finish_local_draft, permitted as template_permitted,
    reserve_local_draft,
};
use super::*;
use gennie_db::{SqliteConnection, params};

// La observación conserva el resultado acotado que persiste execution/store.
const MAX_OBSERVATION_CHARACTERS: usize = 128 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Delivery {
    pub conversation_id: i64,
    pub bot_id: String,
    pub epoch: i64,
    pub provider_thread: Option<String>,
}
impl Delivery {
    pub fn validate(&self) -> Result<()> {
        if self.conversation_id <= 0
            || self.epoch <= 0
            || self.bot_id.is_empty()
            || self.bot_id.len() > 100
            || self.bot_id.chars().any(char::is_control)
            || self
                .provider_thread
                .as_ref()
                .is_some_and(|s| s.is_empty() || s.len() > 200 || s.chars().any(char::is_control))
        {
            return Err("El chat de destino no es válido".into());
        }
        Ok(())
    }
}
fn remote_guide_default() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Guidance {
    #[serde(default = "remote_guide_default")]
    pub use_remote_guide: bool,
    pub objective: String,
    pub scope: String,
    pub signals: Vec<String>,
    pub decision_guidance: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recontact_interval_minutes: Option<u32>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Notice {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guidance: Option<Guidance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<Template>,
    pub event_key: String,
    pub destination: Delivery,
    pub assignment_id: i64,
    pub instance_id: String,
    pub policy_id: String,
    pub policy_revision: u32,
    pub run_id: i64,
    pub title: String,
    pub scheduled_at: String,
    pub state: String,
    pub code: String,
    pub observation: Option<String>,
    pub observation_truncated: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub kind: String,
    pub id: i64,
    pub asked: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<NoticeDraft>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub covered_events: Vec<i64>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NoticeDraft {
    pub source: String,
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    pub advance: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facts: Option<Value>,
}
impl Notice {
    pub fn validate(&self) -> Result<()> {
        self.destination.validate()?;
        if let Some(g) = &self.guidance {
            if g.recontact_interval_minutes == Some(0) {
                return Err("Intervalo para volver a preguntar no válido".into());
            }
            for (text, max) in [
                (&g.objective, 4000),
                (&g.scope, 2000),
                (&g.decision_guidance, 4000),
            ] {
                crate::text(text, max, "Criterio de aviso")?;
            }
            if g.signals.len() > 24 {
                return Err("Demasiados aspectos de seguimiento".into());
            }
            for signal in &g.signals {
                crate::text(signal, 500, "Aspecto de seguimiento")?;
            }
        }
        let expected_key = if let Some(template) = &self.template {
            if !matches!(
                template.kind.as_str(),
                "tasks" | "deadline" | "content" | "change" | "semantic" | "operation" | "action"
            ) || template.id <= 0
                || self.guidance.is_some()
                || self.observation.is_some()
                || self.observation_truncated
                || (template.draft.is_none() && template.text.trim().is_empty())
                || template.text.chars().count() > 1000
                || template.text.contains('\0')
                || (template.kind != "operation" && self.state != "succeeded")
                || (!template.covered_events.is_empty()
                    && (template.kind != "deadline"
                        || !template.asked
                        || template
                            .draft
                            .as_ref()
                            .and_then(|draft| draft.subject.as_ref())
                            .is_none()
                        || template.covered_events.iter().any(|id| *id <= 0)))
            {
                return Err("La plantilla de seguimiento no es válida".into());
            }
            if let Some(draft) = &template.draft {
                crate::text(&draft.source, 200, "Fuente del vencimiento")?;
                if let Some(date) = &draft.date {
                    crate::text(date, 32, "Fecha del vencimiento")?;
                }
                if (template.kind == "deadline") != draft.date.is_some()
                    || (draft.date.is_none() && !draft.facts.as_ref().is_some_and(Value::is_object))
                {
                    return Err("El aviso no identifica el hecho observado".into());
                }
                if let Some(subject) = &draft.subject {
                    crate::text(subject, 120, "Asunto del vencimiento")?;
                }
            }
            format!("assignment-local:{}:{}", template.kind, template.id)
        } else {
            format!("assignment-execution:{}", self.run_id)
        };
        if self.assignment_id <= 0
            || self.run_id <= 0
            || self.policy_revision == 0
            || self.event_key != expected_key
            || self.instance_id.len() != 32
            || !self.instance_id.bytes().all(|b| b.is_ascii_hexdigit())
            || self.policy_id.is_empty()
            || self.policy_id.len() > 100
            || self.policy_id.chars().any(char::is_control)
            || self.title.trim().is_empty()
            || self.title.chars().count() > 200
            || self.title.contains('\0')
            || !["succeeded", "rejected", "uncertain", "cancelled", "skipped"]
                .contains(&self.state.as_str())
            || self.code.is_empty()
            || self.code.len() > 100
            || !self
                .code
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_')
            || self
                .observation
                .as_ref()
                .is_some_and(|s| s.chars().count() > MAX_OBSERVATION_CHARACTERS || s.contains('\0'))
        {
            return Err("El hecho de ejecución no es válido".into());
        }
        schedule::epoch(&self.scheduled_at)?;
        Ok(())
    }
}
pub(super) fn queue(c: &SqliteConnection, run_id: i64) -> Result<()> {
    let (id,revision,at,state,code,output,omitted)=c.query_row("SELECT policy_id,policy_revision,scheduled_at,state,code,output,output_omitted FROM assignment_execution_runs WHERE id=?1",[run_id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,u32>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,Option<String>>(4)?,r.get::<_,Option<String>>(5)?,r.get::<_,bool>(6)?)))?;
    if ["reserved", "running"].contains(&state.as_str()) {
        return Ok(());
    }
    let policy: Policy = c
        .query_row(
            "SELECT document FROM assignment_execution_versions WHERE policy_id=?1 AND revision=?2",
            params![id, revision],
            |r| r.get::<_, String>(0),
        )
        .map(|s| serde_json::from_str(&s))??;
    if policy.assignment.document.monitoring.is_some()
        && policy.trigger == super::Trigger::Preparation
    {
        return templates::queue_operation(c, run_id, code.as_deref().unwrap_or_default());
    }
    if code.as_deref() == Some("target_busy")
        && policy.trigger == super::Trigger::Preparation
        && (policy.contextual_notice || policy.contextual_follow_up())
    {
        return Ok(());
    }
    let Some(destination) = policy.delivery.clone() else {
        return Ok(());
    };
    let guidance = if policy.contextual_notice || policy.contextual_follow_up() {
        let follow = policy
            .assignment
            .document
            .follow_up
            .as_ref()
            .ok_or("Faltan los criterios de seguimiento consentidos")?;
        Some(Guidance {
            use_remote_guide: policy.contextual_notice,
            objective: policy.assignment.document.description.clone(),
            scope: follow.scope.clone(),
            signals: follow.signals.clone(),
            decision_guidance: follow.decision_guidance.clone(),
            recontact_interval_minutes: follow.recontact_interval_minutes,
        })
    } else {
        None
    };
    let original = output
        .filter(|_| state == "succeeded")
        .map(|s| s.replace('\0', ""));
    let truncated = omitted
        || original
            .as_ref()
            .is_some_and(|s| s.chars().count() > MAX_OBSERVATION_CHARACTERS);
    let notice = Notice {
        guidance,
        template: None,
        event_key: format!("assignment-execution:{run_id}"),
        destination,
        assignment_id: policy.assignment.id,
        instance_id: policy.assignment.instance_id,
        policy_id: id,
        policy_revision: revision,
        run_id,
        title: policy.assignment.document.title,
        scheduled_at: at,
        state,
        code: code.unwrap_or_else(|| "outcome_recorded".into()),
        observation: original.map(|s| s.chars().take(MAX_OBSERVATION_CHARACTERS).collect()),
        observation_truncated: truncated,
    };
    notice.validate()?;
    c.execute(
        "INSERT OR IGNORE INTO assignment_execution_notices(run_id,document) VALUES(?1,?2)",
        params![run_id, serde_json::to_string(&notice)?],
    )?;
    Ok(())
}
impl Store {
    pub(super) fn next_execution_notice(&self) -> Result<Option<Notice>> {
        self.db.with_connection(|c| {
            let mut q=c.prepare("SELECT document FROM assignment_execution_notices WHERE state='pending' ORDER BY run_id LIMIT 1")?;
            let text=q.query_map([],|r|r.get::<_,String>(0))?.next().transpose()?;
            text.map(|s|Ok(serde_json::from_str(&s)?)).transpose()
        })
    }
    pub(super) fn next_template_notice(&self) -> Result<Option<Notice>> {
        self.db.with_connection(|db| templates::pending(db))
    }
    pub(super) fn confirm_template(&self, notice: &Notice, delivered: bool) -> Result<()> {
        self.db
            .with_connection(|c| templates::confirm(c, notice, delivered))?;
        self.revision.fetch_add(1, Ordering::Release);
        Ok(())
    }
    pub(super) fn accept_execution_notice(&self, notice: &Notice) -> Result<()> {
        self.db.with_connection(|c| {
            if c.execute("UPDATE assignment_execution_notices SET state='accepted',accepted_at=COALESCE(accepted_at,strftime('%Y-%m-%dT%H:%M:%fZ','now')) WHERE run_id=?1 AND document=?2",params![notice.run_id,serde_json::to_string(notice)?])?!=1 {return Err("El recibo no corresponde al aviso de ejecución".into());}
            Ok(())
        })?;
        self.revision.fetch_add(1, Ordering::Release);
        Ok(())
    }
}
