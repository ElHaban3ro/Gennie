//! Vencimientos locales confirmados por lecturas comparables.
use super::{Condition, Monitoring, Outcome, TemplateStyle};
use crate::{
    execution::Policy,
    schedule::{self, Calendar},
};
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use jiff::{
    RoundMode, Timestamp, TimestampRound, Unit,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const CANDIDATES: &str = "
    FROM assignment_monitoring_deadlines d
    JOIN assignment_execution_policies p ON p.id=d.policy_id AND p.revision=d.policy_revision
    JOIN assignments a ON a.id=p.assignment_id AND a.instance_id=p.instance_id AND a.revision=d.assignment_revision
    WHERE d.active=1 AND d.detected_at IS NULL
      AND ((p.enabled=1 AND p.state='active') OR p.state='completed')";

pub(super) struct Task<'a> {
    pub key: &'a str,
    pub evidence: Option<Evidence<'a>>,
}

pub(super) struct Evidence<'a> {
    pub fields: &'a BTreeMap<String, Value>,
    pub subject: Option<&'a str>,
    pub subject_field: Option<&'a str>,
    pub observed_at: &'a str,
}

fn confirmed_due(value: &str, zone: &TimeZone) -> Option<i64> {
    let bytes = value.as_bytes();
    if bytes.len() < 16
        || !matches!(bytes[10], b'T' | b't' | b' ')
        || bytes[13] != b':'
        || !bytes[11..13]
            .iter()
            .chain(&bytes[14..16])
            .all(u8::is_ascii_digit)
    {
        return None;
    }
    let instant = value.parse::<Timestamp>().ok().or_else(|| {
        // El formato con hora exige un instante inequívoco.
        if !bytes[11..]
            .iter()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b':' | b'.' | b','))
        {
            return None;
        }
        let local = value.parse::<DateTime>().ok()?;
        zone.to_ambiguous_timestamp(local).unambiguous().ok()
    })?;
    Some(
        instant
            .round(
                TimestampRound::new()
                    .smallest(Unit::Second)
                    .mode(RoundMode::Ceil),
            )
            .ok()?
            .as_second(),
    )
}

pub(super) fn all_day_date(value: &Value) -> Option<Date> {
    let date = value.as_object()?.get("date")?.as_str()?;
    let parsed = date.parse::<Date>().ok()?;
    (date.len() == 10 && value.as_object()?.len() == 1 && parsed.to_string() == date)
        .then_some(parsed)
}

pub(super) fn due_instant(value: &Value, zone: &TimeZone) -> Option<(i64, Option<Date>)> {
    if let Some(timestamp) = value.as_str() {
        return confirmed_due(timestamp, zone).map(|due| (due, None));
    }
    let date = all_day_date(value)?;
    let start = zone
        .to_ambiguous_zoned(date.to_datetime(Time::MIN))
        .compatible()
        .ok()?;
    if start.date() != date {
        return None;
    }
    let end = zone
        .to_ambiguous_timestamp(date.tomorrow().ok()?.to_datetime(Time::MIN))
        .compatible()
        .ok()?;
    Some((end.as_second(), Some(date)))
}

/// Proyecta un plazo autorizado a la zona del encargo para redactar una oportunidad.
pub fn opportunity_deadline(value: &Value, timezone: &str) -> Option<Value> {
    let zone = TimeZone::get(timezone).ok()?;
    let (due, day) = due_instant(value, &zone)?;
    if let Some(day) = day {
        return Some(json!({"fecha_local":day.strftime("%d/%m/%Y").to_string()}));
    }
    let local = Timestamp::from_second(due).ok()?.to_zoned(zone);
    Some(json!({
        "fecha_local":local.strftime("%d/%m/%Y a las %H:%M").to_string(),
        "instante":due,
    }))
}

pub(super) fn refresh<'a>(
    db: &SqliteConnection,
    policy_id: &str,
    policy: &Policy,
    stream: &str,
    source_run: i64,
    complete: bool,
    tasks: impl IntoIterator<Item = Task<'a>>,
) -> Result<()> {
    let Some(plan) = &policy.assignment.document.monitoring else {
        return Ok(());
    };
    let rules = plan
        .conditions
        .iter()
        .enumerate()
        .filter_map(|(index, condition)| {
            let Condition::Deadline {
                due_at_field,
                status_field,
                pending_value,
                notify_before_minutes,
            } = condition
            else {
                return None;
            };
            Some((
                index,
                due_at_field,
                status_field,
                pending_value,
                notify_before_minutes,
            ))
        })
        .collect::<Vec<_>>();
    if rules.is_empty() {
        return Ok(());
    }
    let Calendar::Interval { seconds, .. } = policy.calendar else {
        return Err("El vencimiento necesita la cadencia de revisión del encargo".into());
    };
    let zone = TimeZone::get(&policy.assignment.document.timezone)?;
    let policy_revision: u32 = db.query_row(
        "SELECT policy_revision FROM assignment_execution_runs WHERE id=?1",
        [source_run],
        |r| r.get(0),
    )?;

    let until = policy.until.as_deref().map(schedule::epoch).transpose()?;
    if complete {
        db.execute(
            "UPDATE assignment_monitoring_deadlines SET active=0 WHERE policy_id=?1 AND active=1",
            [policy_id],
        )?;
    }
    let mut retire = db.prepare("UPDATE assignment_monitoring_deadlines SET active=0 WHERE policy_id=?1 AND identity_key=?2 AND active=1")?;
    let mut save = db.prepare(
        "INSERT INTO assignment_monitoring_deadlines(policy_id,policy_revision,assignment_revision,stream,identity_key,condition_index,
            source_run_id,due_at,observed_at,valid_until,active,notify_at,subject,due_on,subject_field)
            VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,1,?11,?12,?13,?14)
        ON CONFLICT(policy_id,stream,identity_key,condition_index,due_at) DO UPDATE SET
            policy_revision=excluded.policy_revision,source_run_id=excluded.source_run_id,
            observed_at=excluded.observed_at,valid_until=excluded.valid_until,active=1,
            notify_at=excluded.notify_at,subject=excluded.subject,due_on=excluded.due_on,subject_field=excluded.subject_field",
    )?;
    for task in tasks {
        if !complete {
            retire.execute(params![policy_id, task.key])?;
        }
        let Some(evidence) = task.evidence else {
            continue;
        };
        let observed = schedule::epoch(evidence.observed_at)?;
        let valid_until = observed.saturating_add(seconds);
        let valid_until = until.map_or(valid_until, |end| valid_until.min(end.saturating_add(1)));
        let valid_until = schedule::utc(valid_until)?;
        for (index, due_field, status_field, pending, before) in &rules {
            if evidence.fields.get(*status_field).and_then(Value::as_str) != Some(pending.as_str())
            {
                continue;
            }
            let Some((due, day)) = evidence
                .fields
                .get(*due_field)
                .and_then(|value| due_instant(value, &zone))
            else {
                continue;
            };
            let notify = before.map(|minutes| due - i64::from(minutes) * 60);
            if until.is_some_and(|end| notify.unwrap_or(due) > end)
                || (notify.is_some() && observed >= due)
            {
                continue;
            }
            save.execute(params![
                policy_id,
                policy_revision,
                policy.assignment.revision,
                stream,
                task.key,
                *index as i64,
                source_run,
                schedule::utc(due)?,
                evidence.observed_at,
                valid_until,
                notify.map(schedule::utc).transpose()?,
                evidence.subject,
                day.map(|date| date.to_string()),
                evidence.subject_field,
            ])?;
        }
    }
    Ok(())
}

pub(crate) fn next_wake(db: &SqliteConnection, now: &str) -> Result<Option<String>> {
    Ok(db.query_row(
        &format!(
            "SELECT min(max(coalesce(d.notify_at,d.due_at),d.observed_at)) {CANDIDATES}
         AND d.valid_until>?1 AND coalesce(d.notify_at,d.due_at)<d.valid_until
         AND (d.notify_at IS NULL OR d.due_at>?1)"
        ),
        [now],
        |r| r.get(0),
    )?)
}

pub(crate) fn detect(db: &SqliteConnection, now: &str) -> Result<bool> {
    detect_candidates(db, now, None, "[]")
}

/// Confirma en la misma transacción los vencimientos que coinciden con una oportunidad.
pub(crate) fn detect_coincident(
    db: &SqliteConnection,
    run: i64,
    at: &str,
    plan: &Monitoring,
) -> Result<()> {
    if !plan.guide_authorized()
        || !plan.options.contains(&Outcome::NotifyTemplate)
        || !plan.options.contains(&Outcome::Escalate)
        || plan.template_style != Some(TemplateStyle::Question)
    {
        return Ok(());
    }
    let item_conditions: Vec<_> = plan
        .conditions
        .iter()
        .enumerate()
        .filter_map(|(index, condition)| {
            matches!(condition, Condition::RelevantItem { .. }).then_some(index)
        })
        .collect();
    if !item_conditions.is_empty() {
        detect_candidates(db, at, Some(run), &serde_json::to_string(&item_conditions)?)?;
    }
    Ok(())
}

fn detect_candidates(
    db: &SqliteConnection,
    now: &str,
    related_run: Option<i64>,
    item_conditions: &str,
) -> Result<bool> {
    const RELATED: &str = "FROM assignment_monitoring_events e
        JOIN assignment_monitoring_work w ON w.event_id=e.id AND w.stage='evaluation'
        WHERE e.run_id=?2 AND e.kind='semantic'
          AND e.condition_index IN (SELECT value FROM json_each(?3)) AND e.identity_key=";
    // El recibo local es único por fecha, identidad y condición. Un nuevo sondeo puede retirarlo.
    let mut update = db.prepare(&format!(
        "UPDATE assignment_monitoring_deadlines SET detected_at=?1,detected_run_id=source_run_id WHERE id IN (
            SELECT d.id {CANDIDATES} AND coalesce(d.notify_at,d.due_at)<=?1 AND d.observed_at<=?1 AND d.valid_until>?1
            AND (d.notify_at IS NULL OR d.due_at>?1)
            AND (?2 IS NULL OR (d.source_run_id=?2 AND d.notify_at IS NULL AND EXISTS(SELECT 1 {RELATED} d.identity_key)))
            ORDER BY coalesce(d.notify_at,d.due_at),d.id LIMIT CASE WHEN ?2 IS NULL THEN 64 ELSE -1 END
        ) RETURNING detected_run_id,id,due_at,notify_at IS NOT NULL,subject,due_on,subject_field,identity_key"
    ))?;
    let detected = update
        .query_map(params![now, related_run, item_conditions], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                crate::execution::templates::Deadline {
                    id: r.get(1)?,
                    due: r.get(2)?,
                    advance: r.get(3)?,
                    subject: r.get(4)?,
                    day: r.get(5)?,
                    subject_field: r.get(6)?,
                    covered_events: Vec::new(),
                },
                r.get::<_, String>(7)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let changed = !detected.is_empty();
    for (run, mut deadline, identity) in detected {
        if related_run.is_some() {
            let mut query = db.prepare(&format!("SELECT e.id {RELATED} ?1 ORDER BY e.id"))?;
            deadline.covered_events = query
                .query_map(params![identity, related_run, item_conditions], |row| {
                    row.get(0)
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
        }
        crate::execution::templates::queue_deadline(db, run, deadline)?;
    }
    Ok(changed)
}

pub(crate) fn next_known(db: &SqliteConnection, policy: &str, now: &str) -> Result<Option<Value>> {
    Ok(db.prepare(&format!("SELECT d.due_at,d.valid_until,d.notify_at,d.due_on {CANDIDATES} AND d.policy_id=?1 AND d.valid_until>?2 AND d.observed_at<=?2 AND (d.notify_at IS NULL OR d.due_at>?2) ORDER BY coalesce(d.notify_at,d.due_at),d.id LIMIT 1"))?
        .query_map(params![policy,now], |r| Ok(json!({"due_at":r.get::<_,String>(0)?,"valid_until":r.get::<_,String>(1)?,"notify_at":r.get::<_,Option<String>>(2)?,"due_on":r.get::<_,Option<String>>(3)?})))?
        .next().transpose()?)
}

pub(crate) fn activity(db: &SqliteConnection, run: i64) -> Result<Vec<Value>> {
    let mut query = db.prepare("SELECT id,condition_index,due_at,valid_until,detected_at,active,notify_at,due_on
        FROM assignment_monitoring_deadlines WHERE source_run_id=?1 OR detected_run_id=?1 ORDER BY due_at,id LIMIT 50")?;
    Ok(query.query_map([run], |r| Ok(json!({"id":r.get::<_,i64>(0)?,"condition":r.get::<_,i64>(1)?,
        "due_at":r.get::<_,String>(2)?,"valid_until":r.get::<_,String>(3)?,"detected_at":r.get::<_,Option<String>>(4)?,
        "active":r.get::<_,bool>(5)?,"notify_at":r.get::<_,Option<String>>(6)?,"due_on":r.get::<_,Option<String>>(7)?})))?.collect::<std::result::Result<Vec<_>,_>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmed_timestamps_use_the_agreed_zone_and_reject_inexact_civil_time() {
        let bogota = TimeZone::get("America/Bogota").unwrap();
        let new_york = TimeZone::get("America/New_York").unwrap();
        let epoch = |text| Some(schedule::epoch(text).unwrap());
        assert_eq!(
            confirmed_due("2026-12-08T07:15", &bogota),
            epoch("2026-12-08T12:15:00Z")
        );
        assert_eq!(
            confirmed_due("2026-12-08T12:15:00.001Z", &bogota),
            epoch("2026-12-08T12:15:01Z")
        );
        assert_eq!(
            confirmed_due("2026-11-01T01:30:00-04:00", &new_york),
            epoch("2026-11-01T05:30:00Z")
        );
        for value in [
            "2026-11-01T01:30",
            "2026-03-08T02:30",
            "2026-12-08",
            "2026-12-08Z",
            "sin fecha",
            "",
        ] {
            assert_eq!(confirmed_due(value, &new_york), None, "{value}");
        }
    }
}
