//! Cola durable de valoración y entrega. El proveedor se inyecta fuera del sondeo.
use crate::{
    Store,
    execution::{Policy, Target, notices::Delivery, store, templates},
    monitoring::{
        Condition, Outcome,
        actions::{Action, OBSERVED_THREAD},
    },
};
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use serde_json::{Value, json};
use std::sync::atomic::AtomicBool;

const MAX_PENDING: i64 = 512;
const MAX_CONTEXT: usize = 108_192;
const COVERING_DEADLINE: &str = "FROM assignment_monitoring_notices n
    JOIN json_each(n.document,'$.template.covered_events') AS covered ON covered.value=e.id
    WHERE n.run_id=e.run_id";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Evaluation,
    Delivery,
}

pub struct Job {
    pub id: i64,
    pub event_id: i64,
    pub stage: Stage,
    pub condition_index: usize,
    pub policy: Policy,
    pub policy_id: String,
    pub policy_revision: u32,
    pub run_id: i64,
    pub scheduled_at: String,
    pub context: Option<Value>,
    pub action_id: Option<String>,
}

impl Job {
    pub fn destination(&self) -> Option<&Delivery> {
        self.policy.delivery.as_ref()
    }

    pub fn allows(&self, outcome: Outcome) -> bool {
        self.policy
            .assignment
            .document
            .monitoring
            .as_ref()
            .is_some_and(|plan| {
                plan.options.contains(&outcome)
                    && (outcome == Outcome::Record || self.destination().is_some())
            })
    }

    pub fn action(&self, id: &str) -> Option<&Action> {
        self.destination()?;
        let document = &self.policy.assignment.document;
        let plan = document.monitoring.as_ref()?;
        if !plan.guide_authorized() {
            return None;
        }
        let action = plan.approved_actions.iter().find(|entry| entry.id == id)?;
        action.validate(document.authorization.as_ref()?).ok()?;
        if action.uses_observed_thread() {
            self.observed_gmail_thread(action)?;
        }
        Some(action)
    }

    pub fn observed_gmail_thread(&self, action: &Action) -> Option<(&str, &str)> {
        let (
            Target::Web {
                plugin_id,
                revision,
                ..
            },
            Target::Web {
                plugin_id: action_plugin,
                revision: action_revision,
                ..
            },
        ) = (&self.policy.target, &action.target)
        else {
            return None;
        };
        if !action.uses_observed_thread()
            || plugin_id != action_plugin
            || revision != action_revision
        {
            return None;
        }
        let binding = self.context.as_ref()?.get(OBSERVED_THREAD)?;
        let id = binding["id"].as_str()?;
        let body_hash = binding["body_hash"].as_str()?;
        let hex = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        ((!id.is_empty() && id.len() <= 16 && hex(id)) && body_hash.len() == 64 && hex(body_hash))
            .then_some((id, body_hash))
    }

    fn notice_context(&self) -> Option<Value> {
        let mut context = self.context.clone()?;
        context.as_object_mut()?.remove(OBSERVED_THREAD);
        Some(context)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Completion {
    Record,
    DailyReport,
    NotifyTemplate,
    Escalate,
    NoChoice,
    GuideUnavailable,
    GuideCredentialMissing,
    GuideProviderNotAuthorized,
    EvaluationInterrupted,
    PermissionWithdrawn,
    EscalationQueued,
    ActionSelected(String),
    ActionReview,
    ActionFinished(ActionResult),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionResult {
    pub status: ActionStatus,
    pub web_attempt: Option<i64>,
    pub mcp_attempt: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionStatus {
    Succeeded,
    Rejected,
    Unconfirmed,
}

pub struct Processing {
    pub result: Result<Completion>,
    /// Recibo del adaptador con proveedor, modelo, estado y uso. No contiene la observación.
    pub decision_activity: Option<Value>,
}

/// Implementaciones acotadas deben respetar la señal de cierre. Un error tras reservar
/// conserva la incertidumbre y nunca se reenvía automáticamente.
pub trait Processor: Send + Sync {
    fn process(&self, job: &Job, stopping: &AtomicBool) -> Processing;
}

fn capacity(c: &SqliteConnection) -> Result<bool> {
    Ok(c.query_row(
        "SELECT count(*) FROM assignment_monitoring_work WHERE state IN ('pending','running')",
        [],
        |r| r.get::<_, i64>(0),
    )? < MAX_PENDING)
}

pub(super) fn enqueue_evaluation(
    c: &SqliteConnection,
    event: i64,
    context: Option<Value>,
    consent: bool,
) -> Result<()> {
    let context = context
        .map(|context| serde_json::to_string(&context))
        .transpose()?;
    let omission = if !consent {
        Some("without_guide")
    } else if context
        .as_ref()
        .is_none_or(|encoded| encoded.len() > MAX_CONTEXT)
    {
        Some("context_unavailable")
    } else if !capacity(c)? {
        Some("queue_full")
    } else {
        c.execute("INSERT INTO assignment_monitoring_work(event_id,stage,state,context) VALUES(?1,'evaluation','pending',?2)", params![event, context])?;
        None
    };
    if let Some(omission) = omission {
        c.execute(
            "UPDATE assignment_monitoring_events SET evaluation=?2 WHERE id=?1",
            params![event, omission],
        )?;
    }
    Ok(())
}

pub(crate) fn activity(db: &SqliteConnection, run: i64) -> Result<Vec<Value>> {
    let mut query = db.prepare("SELECT e.id,e.kind,e.condition_index,coalesce(v.state,e.evaluation),v.receipt,
        coalesce(n.state,d.state),coalesce(n.event_key,d.receipt),v.decision_activity,
        d.action_id,coalesce(d.action_receipt,v.action_receipt)
        FROM assignment_monitoring_events e
        LEFT JOIN assignment_monitoring_work v ON v.event_id=e.id AND v.stage='evaluation'
        LEFT JOIN assignment_monitoring_work d ON d.event_id=e.id AND d.stage='delivery'
        LEFT JOIN assignment_monitoring_notices n ON n.event_key='assignment-local:semantic:' || e.id
        WHERE e.run_id=?1 ORDER BY CASE WHEN e.evaluation='queue_full' THEN 0 WHEN e.kind='semantic' THEN 1 ELSE 2 END,e.id LIMIT 50")?;
    let rows = query.query_map([run], |r| Ok((r.get::<_,Option<String>>(7)?, r.get::<_,Option<String>>(9)?, json!({"id":r.get::<_,i64>(0)?,"kind":r.get::<_,String>(1)?,
        "condition":r.get::<_,i64>(2)?,"evaluation":r.get::<_,Option<String>>(3)?,"evaluation_receipt":r.get::<_,Option<String>>(4)?,
        "delivery":r.get::<_,Option<String>>(5)?,"delivery_receipt":r.get::<_,Option<String>>(6)?,"action_id":r.get::<_,Option<String>>(8)?}))))?;
    rows.map(|row| {
        let (report, receipt, mut event) = row?;
        if let Some(report) = report {
            event["decision_activity"] = serde_json::from_str(&report)?;
        }
        if let Some(receipt) = receipt {
            event["action_receipt"] = serde_json::from_str(&receipt)?;
        }
        Ok(event)
    })
    .collect()
}

pub(crate) fn cancel_pending(
    db: &SqliteConnection,
    instance: &str,
    reset_progress: bool,
) -> Result<()> {
    db.execute("UPDATE assignment_monitoring_work SET state='cancelled',context=NULL,receipt='policy_changed'
        WHERE state='pending' AND event_id IN (SELECT id FROM assignment_monitoring_events WHERE instance_id=?1)", [instance])?;
    db.execute("UPDATE assignment_monitoring_work SET context=NULL
        WHERE state='running' AND event_id IN (SELECT id FROM assignment_monitoring_events WHERE instance_id=?1)", [instance])?;
    if reset_progress {
        db.execute("DELETE FROM assignment_monitoring_progress WHERE policy_id IN (SELECT id FROM assignment_execution_policies WHERE instance_id=?1)", [instance])?;
    }
    Ok(())
}

fn configuration(c: &SqliteConnection, event: i64) -> Result<Option<(Policy, usize)>> {
    let (id, revision, index, valid): (String, u32, u32, bool) = c.query_row(
        "SELECT r.policy_id,r.policy_revision,e.condition_index,
         p.revision=r.policy_revision AND p.state IN ('active','completed')
         FROM assignment_monitoring_events e JOIN assignment_execution_runs r ON r.id=e.run_id
         JOIN assignment_execution_policies p ON p.id=r.policy_id WHERE e.id=?1",
        [event],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    if !valid {
        return Ok(None);
    }
    let policy = store::version(c, &id, revision)?;
    Ok(store::current(c, &policy)?.then_some((policy, index as usize)))
}

/// Se comprueba con la conexión del receptor antes de consultar al bot y al guardar su mensaje.
pub fn escalation_permitted(
    db: &SqliteConnection,
    event: i64,
    run: i64,
    revision: u32,
    destination: &Delivery,
) -> Result<bool> {
    let queued: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM assignment_monitoring_events e
        JOIN assignment_execution_runs r ON r.id=e.run_id
        JOIN assignment_monitoring_work v ON v.event_id=e.id AND v.stage='evaluation'
        JOIN assignment_monitoring_work d ON d.event_id=e.id AND d.stage='delivery'
        WHERE e.id=?1 AND e.kind='semantic' AND r.id=?2 AND r.policy_revision=?3
          AND v.state='done' AND v.receipt='escalate'
          AND ((d.state IN ('pending','running') AND d.receipt='escalation_pending') OR
               (d.state='done' AND d.receipt='escalation_queued')))",
        params![event, run, revision],
        |r| r.get(0),
    )?;
    if !queued {
        return Ok(false);
    }
    Ok(configuration(db, event)?.is_some_and(|(policy, _)| {
        policy.delivery.as_ref() == Some(destination)
            && policy
                .assignment
                .document
                .monitoring
                .as_ref()
                .is_some_and(|plan| {
                    plan.guide_authorized() && plan.options.contains(&Outcome::Escalate)
                })
    }))
}

/// Se usa después de validar el destino, en la misma transacción que la reserva del bot.
pub fn reserve_llm(db: &SqliteConnection, event: i64) -> Result<bool> {
    if !configuration(db, event)?
        .is_some_and(|(policy, _)| policy.assignment.document.monitoring.is_some())
    {
        return Ok(false);
    }
    super::inference::reserve(db, event, super::inference::Kind::Llm)
}

pub fn evaluation_permitted(db: &SqliteConnection, job: &Job) -> Result<bool> {
    let reserved = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM assignment_monitoring_work
        WHERE id=?1 AND event_id=?2 AND stage='evaluation' AND state='running')",
        params![job.id, job.event_id],
        |r| r.get::<_, bool>(0),
    )?;
    Ok(reserved
        && configuration(db, job.event_id)?.is_some_and(|(policy, _)| {
            policy
                .assignment
                .document
                .monitoring
                .as_ref()
                .is_some_and(|plan| plan.guide_authorized())
        }))
}

/// La reserva y el inicio visible de la consulta comparten la transacción del llamante.
pub fn reserve_guide(
    db: &SqliteConnection,
    job: &Job,
    provider: &str,
    model: &str,
) -> Result<bool> {
    use super::inference::{self, Kind};
    if !inference::reserve(db, job.event_id, Kind::Guide)? {
        return Ok(false);
    }
    let report = json!({"provider":provider,"model":model,"status":"consulting","usage":{}});
    if db.execute(
        "UPDATE assignment_monitoring_work SET decision_activity=?2
         WHERE id=?1 AND event_id=?3 AND stage='evaluation' AND state='running'",
        params![job.id, report.to_string(), job.event_id],
    )? != 1
    {
        return Err("La valoración ya no está en curso".into());
    }
    Ok(true)
}

pub fn action_permitted(db: &SqliteConnection, job: &Job, action: &Action) -> Result<bool> {
    if job.stage != Stage::Delivery
        || job.action_id.as_deref() != Some(&action.id)
        || job.action(&action.id) != Some(action)
    {
        return Ok(false);
    }
    let reserved = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM assignment_monitoring_work
         WHERE id=?1 AND event_id=?2 AND stage='delivery' AND state='running' AND action_id=?3)",
        params![job.id, job.event_id, action.id],
        |r| r.get::<_, bool>(0),
    )?;
    Ok(reserved
        && configuration(db, job.event_id)?.is_some_and(|(policy, index)| {
            policy.assignment == job.policy.assignment
                && policy.delivery == job.policy.delivery
                && index == job.condition_index
        }))
}

fn group_opportunities(db: &SqliteConnection, job: &mut Job) -> Result<()> {
    if job.stage != Stage::Delivery || job.action_id.is_some() {
        return Ok(());
    }
    let Some(Condition::RelevantItem { subject_field, .. }) = job
        .policy
        .assignment
        .document
        .monitoring
        .as_ref()
        .and_then(|plan| plan.conditions.get(job.condition_index))
    else {
        return Ok(());
    };
    let Some(lead) = job
        .context
        .as_ref()
        .filter(|context| context.get("items").is_none())
    else {
        return Ok(());
    };

    // Las valoraciones de esta lectura se insertaron antes que sus trabajos de entrega.
    // Congela un solo mensaje por revisión y conserva los recibos individuales en Actividad.
    let siblings_filter = format!(
        "FROM assignment_monitoring_work w
        JOIN assignment_monitoring_events e ON e.id=w.event_id
        WHERE e.run_id=?1 AND e.condition_index=?2 AND w.id<>?3 AND w.stage='delivery'
        AND w.state='pending' AND w.receipt='escalation_pending' AND w.context IS NOT NULL
        AND NOT EXISTS(SELECT 1 {COVERING_DEADLINE} AND n.state IN ('pending','delivered'))"
    );
    let condition = i64::try_from(job.condition_index)?;
    let keys = params![job.run_id, condition, job.id];
    let mut query = db.prepare(&format!(
        "SELECT w.context {siblings_filter} ORDER BY w.id LIMIT 9"
    ))?;
    let siblings = query
        .query_map(keys, |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if siblings.is_empty() {
        return Ok(());
    }

    let mut items = vec![lead.clone()];
    let mut other_subjects = Vec::new();
    for context in siblings {
        let item: Value = serde_json::from_str(&context)?;
        if items.len() < 3 {
            items.push(item);
        } else if let Some(subject) = item["fields"][subject_field].as_str() {
            other_subjects.push(subject.chars().take(56).collect::<String>());
        }
    }
    let grouped = db.execute(
        &format!(
            "UPDATE assignment_monitoring_work
        SET state='done',receipt='escalation_grouped',context=NULL
        WHERE id IN (SELECT w.id {siblings_filter})"
        ),
        keys,
    )?;
    let summary = json!({"total": grouped + 1, "items": items, "other_subjects": other_subjects});
    db.execute(
        "UPDATE assignment_monitoring_work SET context=?2 WHERE id=?1",
        params![job.id, summary.to_string()],
    )?;
    job.context = Some(summary);
    Ok(())
}

impl Store {
    pub(crate) fn release_monitoring_work(&self, id: i64) -> Result<()> {
        self.db.with_connection(|db| {
            db.execute("UPDATE assignment_monitoring_work SET state='pending' WHERE id=?1 AND state='running'", [id])?;
            Ok(())
        })
    }

    pub(crate) fn recover_monitoring_work(&self) -> Result<()> {
        self.db.with_connection(|db| {
            let tx = db.transaction()?;
            // Reenviar al buzón local es idempotente. Una valoración remota reservada no se repite.
            tx.execute("UPDATE assignment_monitoring_work SET state='pending' WHERE stage='delivery' AND state='running' AND receipt='escalation_pending'", [])?;
            tx.execute("UPDATE assignment_monitoring_work SET state='uncertain',context=NULL,receipt='interrupted_after_reservation',
                finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
                decision_activity=json_set(decision_activity,'$.status','unconfirmed') WHERE state='running'", [])?;
            tx.commit()?;
            Ok(())
        })
    }

    pub(crate) fn claim_monitoring_work(&self) -> Result<Option<Job>> {
        self.db.with_connection(|db| {
            let tx = db.transaction()?;
            let mut job = None;
            let mut covered_delivery = false;
            loop {
                let pending = tx.prepare(&format!("SELECT w.id,w.event_id,w.stage,w.context,r.policy_id,r.policy_revision,r.id,r.scheduled_at,w.action_id,
                    w.receipt IS 'escalation_pending' AND EXISTS(SELECT 1 {COVERING_DEADLINE} AND n.state='delivered')
                    FROM assignment_monitoring_work w JOIN assignment_monitoring_events e ON e.id=w.event_id
                    JOIN assignment_execution_runs r ON r.id=e.run_id WHERE w.state='pending'
                    AND (w.receipt IS NOT 'escalation_pending'
                        OR NOT EXISTS(SELECT 1 {COVERING_DEADLINE} AND n.state='pending'))
                    ORDER BY w.id LIMIT 1"))?
                    .query_map([], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,String>(2)?,r.get::<_,Option<String>>(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?,r.get::<_,bool>(9)?)))?
                    .next().transpose()?;
                let Some((id,event_id,stage,context,policy_id,policy_revision,run_id,scheduled_at,action_id,covered)) = pending else { break; };
                let Some((policy, condition_index)) = configuration(&tx,event_id)? else {
                    tx.execute("UPDATE assignment_monitoring_work SET state='cancelled',context=NULL,receipt='policy_changed' WHERE id=?1",[id])?;
                    continue;
                };
                if covered {
                    tx.execute("UPDATE assignment_monitoring_work SET state='done',context=NULL,receipt='covered_by_deadline' WHERE id=?1",[id])?;
                    covered_delivery = true;
                    continue;
                }
                tx.execute("UPDATE assignment_monitoring_work SET state='running' WHERE id=?1",[id])?;
                let mut claimed = Job { id, event_id, condition_index, policy, policy_id, policy_revision, run_id, scheduled_at, action_id,
                    stage: if stage == "evaluation" {Stage::Evaluation} else {Stage::Delivery},
                    context: context.map(|value| serde_json::from_str(&value)).transpose()?,
                };
                group_opportunities(&tx, &mut claimed)?;
                job = Some(claimed);
                break;
            }
            tx.commit()?;
            if covered_delivery {
                self.revision.fetch_add(1, std::sync::atomic::Ordering::Release);
            }
            Ok(job)
        })
    }

    pub(crate) fn finish_monitoring_work(
        &self,
        job: &Job,
        processing: Option<Processing>,
    ) -> Result<()> {
        let report = processing
            .as_ref()
            .and_then(|processing| processing.decision_activity.as_ref())
            .map(serde_json::to_string)
            .transpose()?;
        self.db.with_connection(|db| {
            let tx = db.transaction()?;
            let mut action_receipt = None;
            let (state, receipt) = match processing.map(|processing| processing.result) {
                None => ("cancelled","destination_unavailable"),
                Some(Ok(Completion::PermissionWithdrawn)) => ("cancelled","authorization_changed"),
                Some(Ok(Completion::EvaluationInterrupted)) => ("cancelled","evaluation_interrupted"),
                Some(Err(_)) => ("uncertain","result_unconfirmed"),
                Some(Ok(Completion::ActionFinished(result))) if job.stage == Stage::Delivery && job.action_id.is_some() => {
                    action_receipt=Some(json!({"web_attempt_id":result.web_attempt,"mcp_attempt_id":result.mcp_attempt}).to_string());
                    match result.status {
                        ActionStatus::Succeeded => ("done","action_succeeded"),
                        ActionStatus::Rejected => ("done","action_rejected"),
                        ActionStatus::Unconfirmed => ("uncertain","action_unconfirmed"),
                    }
                }
                Some(Ok(_)) if configuration(&tx,job.event_id)?.is_none() => ("cancelled","policy_changed"),
                Some(Ok(Completion::Record)) if job.stage == Stage::Evaluation => ("done","record"),
                Some(Ok(Completion::DailyReport)) if job.stage == Stage::Evaluation
                    && job.allows(Outcome::DailyReport) => ("done","daily_report"),
                Some(Ok(Completion::NoChoice)) if job.stage == Stage::Evaluation => ("done","no_choice"),
                Some(Ok(Completion::GuideUnavailable)) if job.stage == Stage::Evaluation => ("done","guide_unavailable"),
                Some(Ok(Completion::GuideCredentialMissing)) if job.stage == Stage::Evaluation => ("done","guide_credential_missing"),
                Some(Ok(Completion::GuideProviderNotAuthorized)) if job.stage == Stage::Evaluation => ("done","guide_provider_not_authorized"),
                Some(Ok(Completion::NotifyTemplate)) if job.stage == Stage::Evaluation
                    && job.allows(Outcome::NotifyTemplate) => {
                    templates::queue_semantic(&tx,job.run_id,job.event_id,job.notice_context())?;
                    ("done","notify_template")
                }
                Some(Ok(Completion::Escalate)) if job.stage == Stage::Evaluation && job.allows(Outcome::Escalate)
                    && job.context.is_some() => {
                    let context = job.notice_context().map(|value| value.to_string());
                    tx.execute("INSERT INTO assignment_monitoring_work(event_id,stage,state,context,receipt)
                        VALUES(?1,'delivery','pending',?2,'escalation_pending')", params![job.event_id,context])?;
                    ("done","escalate")
                }
                Some(Ok(Completion::EscalationQueued)) if job.stage == Stage::Delivery => ("done","escalation_queued"),
                Some(Ok(Completion::ActionSelected(id))) if job.stage == Stage::Evaluation && job.action(&id).is_some() => {
                    let binding = job.action(&id).and_then(|action| job.observed_gmail_thread(action))
                        .map(|(id, hash)| json!({(OBSERVED_THREAD):{"id":id,"body_hash":hash}}).to_string());
                    tx.execute("INSERT INTO assignment_monitoring_work(event_id,stage,state,receipt,action_id,context)
                        VALUES(?1,'delivery','pending','action_pending',?2,?3)", params![job.event_id,id,binding])?;
                    ("done","action_selected")
                }
                Some(Ok(Completion::ActionReview)) if job.stage == Stage::Evaluation && job.allows(Outcome::ProposeAction) => {
                    let destination = job.destination().ok_or("Falta el chat de la propuesta")?;
                    let id = crate::proposals::queue_action_review(&tx, job.event_id, &job.policy.assignment, destination)?;
                    action_receipt=Some(json!({"proposal_id":id}).to_string());
                    ("done","action_scope_proposed")
                }
                Some(Ok(_)) => ("done","unsupported_choice"),
            };
            let summary_label = matches!(receipt, "daily_report" | "notify_template" | "escalate" | "action_selected")
                .then(|| job.context.as_ref()?.get("referencia")?.as_str())
                .flatten()
                .map(|label| label.split_whitespace().collect::<Vec<_>>().join(" ")
                    .chars().filter(|ch| !ch.is_control()).take(120).collect::<String>())
                .filter(|label| !label.is_empty());
            if tx.execute("UPDATE assignment_monitoring_work SET state=?2,receipt=?3,context=NULL,
                decision_activity=coalesce(?4,json_set(decision_activity,'$.status',CASE WHEN ?2='uncertain' THEN 'unconfirmed' ELSE 'cancelled' END)),
                action_receipt=?5,finished_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),summary_label=?6 WHERE id=?1 AND state='running'",
                params![job.id,state,receipt,report,action_receipt,summary_label])? != 1
            {
                return Err("El trabajo de seguimiento ya se resolvió".into());
            }
            if job.stage == Stage::Delivery
                && let Some(action) = job.action_id.as_deref().and_then(|id| job.action(id))
                && action.uses_observed_thread()
                && matches!(receipt, "action_succeeded" | "action_rejected" | "action_unconfirmed" | "result_unconfirmed")
            {
                let label: Option<String> = tx.query_row(
                    "SELECT summary_label FROM assignment_monitoring_work WHERE event_id=?1 AND stage='evaluation'",
                    [job.event_id], |row| row.get(0),
                )?;
                templates::queue_action(&tx, job.run_id, job.event_id, &action.description, receipt, label)?;
            }
            tx.commit()?;
            Ok(())
        })?;
        self.revision
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}
