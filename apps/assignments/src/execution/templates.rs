//! Avisos deterministas de hechos locales. Se persisten junto con el hecho que los origina.
use super::{
    notices::{Notice, Template},
    schedule, store,
};
use crate::monitoring::{Condition, Monitoring, Outcome, TemplateStyle};
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use serde_json::{Value, json};

enum Fact {
    Deadline {
        id: i64,
        due: String,
        advance: bool,
        subject: Option<String>,
    },
    Empty(i64, String),
    Inactivity(i64, String),
    Change(i64, String),
    Semantic(i64),
    Operation(&'static str),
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
    let (kind, fact_id, sentence, question) = match fact {
        Fact::Deadline {
            id,
            due,
            advance,
            subject,
        } => {
            let subject = subject.map_or_else(
                || "Un recordatorio pendiente".into(),
                |title| format!("«{title}»"),
            );
            let verb = if advance { "vence" } else { "venció" };
            (
                "deadline",
                id,
                format!("{subject} {verb} el {}.", civil(&due)?),
                " ¿Sigue pendiente esta tarea?",
            )
        }
        Fact::Empty(fact, field) => (
            "content",
            fact,
            format!("El campo «{field}» está vacío."),
            " ¿Quieres completar ese campo?",
        ),
        Fact::Inactivity(fact, since) => (
            "content",
            fact,
            format!(
                "Sin cambios observados desde el {} en los campos de seguimiento.",
                civil(&since)?
            ),
            " ¿Quieres revisar esta entrada?",
        ),
        Fact::Change(event, field) => (
            "change",
            event,
            format!("Observé un cambio en el campo «{field}»."),
            " ¿Quieres revisar ese cambio?",
        ),
        Fact::Semantic(event) => (
            "semantic",
            event,
            "Encontré un mensaje que coincide con lo que estamos siguiendo.".into(),
            " ¿Quieres revisar esa novedad?",
        ),
        Fact::Operation(text) => ("operation", run, text.into(), ""),
    };
    let asked = plan.template_style == Some(TemplateStyle::Question) && !question.is_empty();
    let title = policy.assignment.document.title;
    let text = format!(
        "Encargo «{title}». {sentence}{}",
        if asked { question } else { "" }
    );
    let notice = Notice {
        guidance: None,
        template: Some(Template {
            kind: kind.into(),
            id: fact_id,
            asked,
            text,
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

pub(super) fn queue_observation(db: &SqliteConnection, run: i64, plan: &Monitoring) -> Result<()> {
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
            Fact::Inactivity(id, since.ok_or("Falta la referencia de inactividad")?)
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

pub(crate) fn queue_deadline(
    db: &SqliteConnection,
    run: i64,
    id: i64,
    due: String,
    advance: bool,
    subject: Option<String>,
) -> Result<()> {
    queue(
        db,
        run,
        Fact::Deadline {
            id,
            due,
            advance,
            subject,
        },
    )
}

pub(crate) fn queue_semantic(db: &SqliteConnection, run: i64, event: i64) -> Result<()> {
    queue(db, run, Fact::Semantic(event))
}

pub(super) fn queue_operation(db: &SqliteConnection, run: i64, code: &str) -> Result<()> {
    let text = match code {
        "preflight_failed" => "La comprobación de la fuente falló y la revisión quedó pausada.",
        "rejected_before_effect" => "La fuente rechazó la revisión y el encargo quedó pausado.",
        "effect_unconfirmed" => {
            "La revisión quedó pausada. Comprueba el intento antes de reactivarla."
        }
        _ => return Ok(()),
    };
    queue(db, run, Fact::Operation(text))
}

pub(super) fn pending(db: &SqliteConnection) -> Result<Option<Notice>> {
    let text:Option<String> = db.prepare("SELECT document FROM assignment_monitoring_notices WHERE state='pending' ORDER BY created_at,event_key LIMIT 1")?
        .query_map([],|r|r.get(0))?.next().transpose()?;
    Ok(text.map(|body| serde_json::from_str(&body)).transpose()?)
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
        if template.kind == "semantic" {
            return Ok(false);
        }
        let mut previous = store::version(db, &notice.policy_id, notice.policy_revision)?;
        let Some(plan) = previous.assignment.document.monitoring.as_mut() else {
            return Ok(false);
        };
        if !plan.guide_authorized() {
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
