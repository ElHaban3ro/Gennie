//! Hechos locales persistidos junto con el aviso que redactará el Asistente.
use super::{
    notices::{Notice, NoticeDraft, Template},
    schedule, store,
};
use crate::monitoring::{Condition, Monitoring, Outcome, TemplateStyle};
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use serde_json::{Value, json};

enum Fact {
    Deadline(Deadline),
    Tasks(Value),
    Empty(i64, String),
    Inactivity(i64, String, Vec<String>),
    Change(i64, String),
    Semantic(i64, Option<Value>),
    Action(i64, String, &'static str, Option<String>),
    Operation(&'static str),
}

pub(crate) struct Deadline {
    pub id: i64,
    pub due: String,
    pub advance: bool,
    pub subject: Option<String>,
    pub day: Option<String>,
    pub subject_field: Option<String>,
    pub covered_events: Vec<i64>,
}

fn queue(db: &SqliteConnection, run: i64, fact: Fact) -> Result<()> {
    let (id,revision,scheduled,state,code): (String,u32,String,String,Option<String>) = db.query_row(
        "SELECT policy_id,policy_revision,scheduled_at,state,code FROM assignment_execution_runs WHERE id=?1",
        [run], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)),
    )?;
    let policy = store::version(db, &id, revision)?;
    let Some(plan) = policy.assignment.document.monitoring.as_ref() else {
        return Ok(());
    };
    let Some(destination) = policy.delivery else {
        return Ok(());
    };
    if !plan.options.contains(&Outcome::NotifyTemplate) {
        return Ok(());
    }
    let zone = jiff::tz::TimeZone::get(&policy.assignment.document.timezone)?;
    let civil = |value: &str| -> Result<String> {
        let time = jiff::Timestamp::from_second(schedule::epoch(value)?)?;
        Ok(time
            .to_zoned(zone.clone())
            .strftime("%d/%m/%Y %H:%M:%S")
            .to_string())
    };
    let mut draft = NoticeDraft {
        source: plan.source.name.clone(),
        subject: None,
        date: None,
        advance: false,
        facts: None,
    };
    let mut covered_events = Vec::new();
    let (kind, fact_id) = match fact {
        Fact::Tasks(updates) => {
            draft.facts = Some(updates);
            ("tasks", run)
        }
        Fact::Deadline(deadline) => {
            draft.date = Some(match deadline.day {
                Some(day) => day
                    .parse::<jiff::civil::Date>()?
                    .strftime("%d/%m/%Y")
                    .to_string(),
                None => civil(&deadline.due)?,
            });
            draft.subject = deadline.subject.filter(|_| {
                !plan.guide_authorized()
                    || deadline
                        .subject_field
                        .as_ref()
                        .is_some_and(|field| plan.share_with_guide.contains(field))
            });
            draft.advance = deadline.advance;
            if draft.subject.is_some() && !deadline.covered_events.is_empty() {
                draft.facts = Some(json!({"offer_help":true}));
                covered_events = deadline.covered_events;
            }
            ("deadline", deadline.id)
        }
        Fact::Empty(id, field) => {
            draft.facts = Some(json!({"event":"empty_field","field":field}));
            ("content", id)
        }
        Fact::Inactivity(id, since, fields) => {
            draft.facts =
                Some(json!({"event":"inactivity","since":civil(&since)?,"fields":fields}));
            ("content", id)
        }
        Fact::Change(id, field) => {
            draft.facts = Some(json!({"event":"changed_field","field":field}));
            ("change", id)
        }
        Fact::Semantic(id, context) => {
            draft.facts = Some(if plan.options.contains(&Outcome::DailyReport) {
                let reference = context
                    .as_ref()
                    .and_then(|value| value["referencia"].as_str())
                    .map(|text| text.chars().take(120).collect::<String>());
                json!({"event":"urgent_message","reference":reference})
            } else {
                json!({"event":"relevant_observation","observation":context})
            });
            ("semantic", id)
        }
        Fact::Action(id, action, receipt, label) => {
            draft.facts = Some(
                json!({"event":"monitored_action","action":action,"receipt":receipt,"reference":label}),
            );
            ("action", id)
        }
        Fact::Operation(code) => {
            draft.facts = Some(json!({"event":code,"paused":true}));
            ("operation", run)
        }
    };
    let asked = plan.template_style == Some(TemplateStyle::Question)
        && !matches!(kind, "operation" | "action");
    let title = policy.assignment.document.title;
    let notice = Notice {
        guidance: None,
        template: Some(Template {
            kind: kind.into(),
            id: fact_id,
            asked,
            text: String::new(),
            draft: Some(draft),
            covered_events,
        }),
        event_key: format!("assignment-local:{kind}:{fact_id}"),
        destination,
        assignment_id: policy.assignment.id,
        instance_id: policy.assignment.instance_id,
        policy_id: id,
        policy_revision: revision,
        run_id: run,
        title,
        scheduled_at: scheduled,
        state,
        code: code.unwrap_or_else(|| "outcome_recorded".into()),
        observation: None,
        observation_truncated: false,
    };
    notice.validate()?;
    db.execute("INSERT INTO assignment_monitoring_notices(event_key,run_id,document) VALUES(?1,?2,?3) ON CONFLICT(event_key) DO NOTHING",
        params![notice.event_key,run,serde_json::to_string(&notice)?])?;
    Ok(())
}

pub(super) fn queue_observation(
    db: &SqliteConnection,
    run: i64,
    plan: &Monitoring,
    updates: Option<Value>,
) -> Result<()> {
    if let Some(facts) = updates {
        queue(db, run, Fact::Tasks(facts))?;
    }
    if !plan.options.contains(&Outcome::NotifyTemplate) {
        return Ok(());
    }
    let mut query = db.prepare(
        "SELECT id,kind,fields,unchanged_since FROM assignment_monitoring_local_facts WHERE recorded_run_id=?1 ORDER BY id"
    )?;
    for row in query.query_map([run], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })? {
        let (id, kind, fields, since) = row?;
        let fact = if kind == "empty_field" {
            Fact::Empty(id, serde_json::from_str::<Vec<String>>(&fields)?.join(", "))
        } else {
            Fact::Inactivity(
                id,
                since.ok_or("Falta la referencia de inactividad")?,
                serde_json::from_str(&fields)?,
            )
        };
        queue(db, run, fact)?;
    }
    let mut changes = db.prepare(
        "SELECT id,condition_index FROM assignment_monitoring_events
        WHERE run_id=?1 AND kind='changed' AND condition_index>=0 ORDER BY id",
    )?;
    for row in changes.query_map([run], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?)))? {
        let (event, index) = row?;
        if let Some(Condition::Changed { field }) = plan.conditions.get(index as usize) {
            queue(db, run, Fact::Change(event, field.clone()))?;
        }
    }
    Ok(())
}

pub(crate) fn queue_deadline(db: &SqliteConnection, run: i64, deadline: Deadline) -> Result<()> {
    queue(db, run, Fact::Deadline(deadline))
}

pub(crate) fn queue_semantic(
    db: &SqliteConnection,
    run: i64,
    event: i64,
    context: Option<Value>,
) -> Result<()> {
    queue(db, run, Fact::Semantic(event, context))
}

pub(crate) fn queue_action(
    db: &SqliteConnection,
    run: i64,
    event: i64,
    action: &str,
    receipt: &'static str,
    label: Option<String>,
) -> Result<()> {
    queue(db, run, Fact::Action(event, action.into(), receipt, label))
}

pub(super) fn queue_operation(db: &SqliteConnection, run: i64, code: &str) -> Result<()> {
    let kind = match code {
        "preflight_failed" => "source_check_failed",
        "rejected_before_effect" => "source_rejected_review",
        "effect_unconfirmed" => "effect_unconfirmed",
        _ => return Ok(()),
    };
    queue(db, run, Fact::Operation(kind))
}

pub(super) fn pending(db: &SqliteConnection) -> Result<Option<Notice>> {
    let text:Option<String> = db.prepare("SELECT document FROM assignment_monitoring_notices WHERE state='pending' AND drafting=0 ORDER BY created_at,event_key LIMIT 1")?
        .query_map([],|r|r.get(0))?.next().transpose()?;
    Ok(text.map(|body| serde_json::from_str(&body)).transpose()?)
}

/// Confirma la salida de la cola del Runner dentro de la transacción de entrada del bot.
pub fn draft_handoff(db: &SqliteConnection, notice: &Notice) -> Result<bool> {
    if notice
        .template
        .as_ref()
        .and_then(|t| t.draft.as_ref())
        .is_none()
        || !permitted(db, notice)?
    {
        return Ok(false);
    }
    Ok(db.execute(
        "UPDATE assignment_monitoring_notices SET drafting=1 WHERE event_key=?1 AND state='pending'",
        [&notice.event_key],
    )? == 1)
}

pub fn draft_notice(db: &SqliteConnection, key: &str) -> Result<Option<Notice>> {
    let document: Option<String> = db.prepare(
        "SELECT document FROM assignment_monitoring_notices WHERE event_key=?1 AND drafting=1 AND state='pending'",
    )?.query_map([key], |row| row.get(0))?.next().transpose()?;
    Ok(document
        .map(|text| serde_json::from_str(&text))
        .transpose()?)
}

pub fn finish_local_draft(db: &SqliteConnection, key: &str, delivered: bool) -> Result<()> {
    let notice = draft_notice(db, key)?.ok_or("Falta el aviso pendiente de redacción")?;
    confirm(db, &notice, delivered)
}

pub fn reserve_local_draft(db: &SqliteConnection, notice: &Notice) -> Result<bool> {
    Ok(db.execute(
        "UPDATE assignment_monitoring_notices SET draft_attempt_day=date('now')
         WHERE event_key=?1 AND drafting=1 AND state='pending' AND draft_attempt_day IS NULL",
        [&notice.event_key],
    )? == 1)
}

pub(super) fn confirm(db: &SqliteConnection, notice: &Notice, delivered: bool) -> Result<()> {
    if db.execute("UPDATE assignment_monitoring_notices SET state=?3,confirmed_at=coalesce(confirmed_at,strftime('%Y-%m-%dT%H:%M:%fZ','now')) WHERE event_key=?1 AND document=?2 AND state IN ('pending',?3)",
        params![notice.event_key,serde_json::to_string(notice)?,if delivered {"delivered"} else {"discarded"}])?!=1 {
        return Err("El recibo no corresponde a la plantilla de Encargos".into());
    }
    Ok(())
}

/// Revalida con la conexión prestada de la misma transacción que guarda el mensaje.
pub fn permitted(db: &SqliteConnection, notice: &Notice) -> Result<bool> {
    let Some(template) = &notice.template else {
        return Ok(false);
    };
    let same:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM assignment_monitoring_notices WHERE event_key=?1 AND state='pending' AND document=?2)",
        params![notice.event_key,serde_json::to_string(notice)?],|r|r.get(0))?;
    if !same {
        return Ok(false);
    }
    let expected = if template.kind == "operation" {
        "('paused','review_required')"
    } else {
        "('active','completed')"
    };
    let latest: Option<u32> = db
        .prepare(&format!(
            "SELECT revision FROM assignment_execution_policies WHERE id=?1 AND state IN {expected}"
        ))?
        .query_map([&notice.policy_id], |r| r.get(0))?
        .next()
        .transpose()?;
    let Some(latest) = latest else {
        return Ok(false);
    };
    let policy = store::version(db, &notice.policy_id, latest)?;
    if !store::current(db, &policy)? {
        return Ok(false);
    }
    if latest != notice.policy_revision {
        if matches!(template.kind.as_str(), "semantic" | "action" | "tasks") {
            return Ok(false);
        }
        let mut previous = store::version(db, &notice.policy_id, notice.policy_revision)?;
        let Some(plan) = previous.assignment.document.monitoring.as_mut() else {
            return Ok(false);
        };
        if !plan.guide_authorized() {
            return Ok(false);
        }
        if template.kind == "deadline"
            && template.draft.as_ref().is_some_and(|draft| draft.subject.is_some()
                || plan.conditions.iter().any(|condition| matches!(condition,
                    Condition::Deadline { due_at_field, .. } if plan.share_with_guide.contains(due_at_field))))
        {
            return Ok(false);
        }
        plan.revoke_guide();
        previous.assignment.revision = policy.assignment.revision;
        if serde_json::to_value(previous)? != serde_json::to_value(&policy)? {
            return Ok(false);
        }
    }
    let permitted=match template.kind.as_str() {
        "deadline" => db.query_row("SELECT EXISTS(SELECT 1 FROM assignment_monitoring_deadlines WHERE id=?1 AND active=1 AND detected_run_id=?2 AND policy_revision IN (?3,?4)
            AND (notify_at IS NULL OR datetime(due_at)>datetime('now')))",
            params![template.id,notice.run_id,notice.policy_revision,latest],|r|r.get(0))?,
        "content" => db.query_row("SELECT EXISTS(SELECT 1 FROM assignment_monitoring_local_facts
            WHERE id=?1 AND recorded_run_id=?2 AND latest_run_id=(SELECT max(id) FROM assignment_execution_runs
                WHERE policy_id=?3 AND policy_revision IN (?4,?5) AND state='succeeded' AND code='observation_recorded'))",
            params![template.id,notice.run_id,notice.policy_id,notice.policy_revision,latest],|r|r.get(0))?,
        "semantic" => db.query_row("SELECT EXISTS(SELECT 1 FROM assignment_monitoring_events e
            JOIN assignment_monitoring_work w ON w.event_id=e.id AND w.stage='evaluation'
            WHERE e.id=?1 AND e.run_id=?2 AND e.kind='semantic' AND w.state='done' AND w.receipt='notify_template')",
            params![template.id,notice.run_id],|r|r.get::<_,bool>(0))?,
        "action" => db.query_row("SELECT EXISTS(SELECT 1 FROM assignment_monitoring_events e
            JOIN assignment_monitoring_work w ON w.event_id=e.id AND w.stage='delivery'
            WHERE e.id=?1 AND e.run_id=?2 AND w.action_id IS NOT NULL
              AND w.receipt IN ('action_succeeded','action_rejected','action_unconfirmed','result_unconfirmed'))",
            params![template.id,notice.run_id],|r|r.get::<_,bool>(0))?,
        "tasks" => policy.assignment.document.monitoring.as_ref().is_some_and(|plan|plan.task_updates) && template.id==notice.run_id && db.query_row("SELECT max(id)=?1 FROM assignment_execution_runs WHERE policy_id=?2 AND state='succeeded' AND code='observation_recorded'",params![notice.run_id,notice.policy_id],|r|r.get::<_,Option<bool>>(0))?.unwrap_or(false),
        "change" | "operation" => true,
        _ => false,
    };
    Ok(permitted)
}

pub(super) fn activity(db: &SqliteConnection, run: i64) -> Result<Vec<Value>> {
    let mut query=db.prepare("SELECT event_key,state,confirmed_at,json_extract(document,'$.template.kind'),json_extract(document,'$.template.id'),json_extract(document,'$.template.asked')
        FROM assignment_monitoring_notices WHERE run_id=?1 ORDER BY event_key LIMIT 50")?;
    Ok(query.query_map([run],|r| Ok(json!({"key":r.get::<_,String>(0)?,"state":r.get::<_,String>(1)?,"confirmed_at":r.get::<_,Option<String>>(2)?,
        "kind":r.get::<_,String>(3)?,"id":r.get::<_,i64>(4)?,"asked":r.get::<_,bool>(5)? && r.get::<_,String>(1)?=="delivered"})))?
        .collect::<std::result::Result<Vec<_>,_>>()?)
}
