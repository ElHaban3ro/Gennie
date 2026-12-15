//! El estado terminal del trabajo hace entregable el aviso en el mismo commit.
use super::*;
use gennie_llm::delegation::{BossResult as Outcome, Kind, Update};

pub(super) fn subscribe(
    c: &SqliteConnection,
    job: i64,
    chat: &Origin,
    activate: bool,
) -> Result<()> {
    chat.validate()?;
    c.execute(
        "INSERT INTO plugin_boss_notices(job_id,recipient,activate_monitoring)
        SELECT id,?2,?3 FROM plugin_boss_jobs WHERE id=?1 AND status IN ('queued','running')
        ON CONFLICT(job_id,recipient) DO UPDATE SET activate_monitoring=max(activate_monitoring,excluded.activate_monitoring)",
        params![job, serde_json::to_string(chat)?,activate],
    )?;
    Ok(())
}

pub(super) fn flush(controller: &Controller) -> Result<()> {
    let db = &controller.0.store.0;
    let pending = db.with_connection(|c| {
        let mut q = c.prepare(
            "SELECT n.id,n.recipient,j.id,j.plugin_id,j.assignment_id,j.status,
            json_extract(j.generation,'$.check.status'),j.origin,n.activate_monitoring,n.activation_confirmed
            FROM plugin_boss_notices n JOIN plugin_boss_jobs j ON j.id=n.job_id
            WHERE n.accepted=0 AND j.status NOT IN ('queued','running') ORDER BY n.id",
        )?;
        Ok(q.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, bool>(8)?,r.get::<_,Option<bool>>(9)?,
            ))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?)
    })?;
    // El diario toma la misma conexión. Nunca llamarlo dentro de la transacción.
    let mut failed = false;
    for (id, recipient, job_id, plugin_id, assignment, status, check, site, activate, confirmed) in
        pending
    {
        let outcome = match (status.as_str(), check.as_deref()) {
            ("saved", Some("match")) => Outcome::Verified,
            ("saved", _) => Outcome::Inconclusive,
            ("partial", _) => Outcome::Partial,
            ("blocked", _) => Outcome::Blocked,
            ("interrupted", _) => Outcome::Interrupted,
            _ => Outcome::Failed,
        };
        let origin = serde_json::from_str(&recipient)?;
        let outcome = if activate && assignment.is_some() && outcome == Outcome::Verified {
            let confirmed = if let Some(confirmed) = confirmed {
                confirmed
            } else {
                let Ok(confirmed) = controller
                    .0
                    .journal
                    .start_monitoring(controller, job_id, &origin)
                else {
                    failed = true;
                    continue;
                };
                db.with_connection(|c| {
                    c.execute(
                        "UPDATE plugin_boss_notices SET activation_confirmed=?1 WHERE id=?2",
                        params![confirmed, id],
                    )?;
                    Ok(())
                })?;
                confirmed
            };
            if confirmed {
                Outcome::MonitoringActive
            } else {
                Outcome::MonitoringPending
            }
        } else {
            outcome
        };
        let key = format!("ca2web-boss:{job_id}:{id}");
        let label = site.split_once("://").map_or("", |(_, host)| host);
        let display_name = match assignment {
            Some(number) => format!("Encargo {number} · {label}"),
            None => format!("{plugin_id} · {label}"),
        };
        let update = Update {
            event_key: format!("{key}:result"),
            delegation_id: key.clone(),
            request_id: key,
            origin,
            source_id: "ca2web_boss".into(),
            job_id,
            plugin_id,
            display_name: display_name.chars().take(300).collect(),
            objective: "Informar del resultado de la construcción del plugin".into(),
            sequence: 1,
            state: outcome.state(),
            kind: Kind::BossResult(outcome),
            detail: status,
        };
        if controller.0.journal.deliver(&update).is_err() {
            failed = true;
            continue;
        }
        db.with_connection(|c| {
            c.execute(
                "UPDATE plugin_boss_notices SET accepted=1 WHERE id=?1",
                [id],
            )?;
            Ok(())
        })?;
    }
    if failed {
        return Err("Quedan avisos de Ca2Web Boss pendientes".into());
    }
    Ok(())
}
