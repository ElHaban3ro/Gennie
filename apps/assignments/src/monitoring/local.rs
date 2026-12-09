//! Reglas de contenido basadas en campos acreditados por la fuente.
use super::{Condition, Monitoring};
use crate::schedule::{self, Calendar};
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Evidence {
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub blank: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    streaks: BTreeMap<usize, Streak>,
}

impl Evidence {
    pub fn is_empty(&self) -> bool {
        self.blank.is_empty() && self.streaks.is_empty()
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct Streak {
    first_run: i64,
    since: String,
    last_seen: String,
}

pub(super) struct Previous<'a> {
    pub fields: &'a BTreeMap<String, String>,
    pub evidence: &'a Evidence,
}

pub(super) struct Evaluation<'a> {
    db: &'a SqliteConnection,
    run: i64,
    rules: Vec<(usize, &'a Condition)>,
    contiguous: bool,
}

impl<'a> Evaluation<'a> {
    pub(super) fn for_reading(
        db: &'a SqliteConnection,
        run: i64,
        calendar: &Calendar,
        plan: &'a Monitoring,
        previous_run: Option<i64>,
    ) -> Result<Option<Self>> {
        let rules: Vec<_> = plan
            .conditions
            .iter()
            .enumerate()
            .filter(|(_, condition)| {
                matches!(
                    condition,
                    Condition::EmptyField { .. } | Condition::Inactivity { .. }
                )
            })
            .collect();
        if rules.is_empty() {
            return Ok(None);
        }
        let Calendar::Interval { seconds, .. } = *calendar else {
            return Err("Las reglas locales necesitan la cadencia de revisión del encargo".into());
        };
        let contiguous = match previous_run {
            None => false,
            Some(previous) => db.query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM assignment_execution_runs current
                    JOIN assignment_execution_runs prior
                      ON prior.policy_id=current.policy_id AND prior.policy_revision=current.policy_revision
                    WHERE current.id=?1 AND prior.id=?2 AND prior.state='succeeded' AND prior.code='observation_recorded'
                      AND unixepoch(current.scheduled_at)-unixepoch(prior.scheduled_at)=?3*(
                        1+(SELECT count(*) FROM assignment_execution_runs page
                           WHERE page.policy_id=current.policy_id AND page.id>prior.id AND page.id<current.id
                             AND page.policy_revision=current.policy_revision AND page.state='succeeded' AND page.code='page_recorded')
                      )
                      AND NOT EXISTS(
                        SELECT 1 FROM assignment_execution_runs attempt
                        WHERE attempt.policy_id=current.policy_id AND attempt.id>prior.id AND attempt.id<current.id
                          AND (attempt.policy_revision<>current.policy_revision OR attempt.state<>'succeeded'
                               OR attempt.code IS NOT 'page_recorded')
                    )
                )", params![run, previous, seconds], |r| r.get(0),
            )?,
        };
        Ok(Some(Self {
            db,
            run,
            rules,
            contiguous,
        }))
    }

    pub(super) fn assess(
        &self,
        key: &str,
        at: &str,
        fingerprints: &BTreeMap<String, String>,
        evidence: &mut Evidence,
        earlier: Option<Previous<'_>>,
    ) -> Result<()> {
        let earlier = earlier.filter(|_| self.contiguous);
        for (index, rule) in &self.rules {
            let (kind, fields, comparable, minimum) = match rule {
                Condition::EmptyField { field } if evidence.blank.contains(field) => {
                    ("empty_field", std::slice::from_ref(field), true, 0)
                }
                Condition::Inactivity {
                    fields,
                    after_minutes,
                } if fields.iter().all(|field| fingerprints.contains_key(field)) => (
                    "inactivity",
                    fields.as_slice(),
                    earlier.as_ref().is_some_and(|old| {
                        fields
                            .iter()
                            .all(|field| old.fields.get(field) == fingerprints.get(field))
                    }),
                    i64::from(after_minutes.unwrap_or(0)) * 60,
                ),
                _ => continue,
            };
            let previous = earlier
                .as_ref()
                .and_then(|old| old.evidence.streaks.get(index))
                .filter(|streak| comparable && at > streak.last_seen.as_str());
            let streak = match previous {
                Some(streak) => Streak {
                    last_seen: at.into(),
                    ..streak.clone()
                },
                None => Streak {
                    first_run: self.run,
                    since: at.into(),
                    last_seen: at.into(),
                },
            };
            let ready = kind == "empty_field"
                || (previous.is_some()
                    && schedule::epoch(at)?.saturating_sub(schedule::epoch(&streak.since)?)
                        >= minimum);
            if ready {
                self.db.execute(
                    "INSERT INTO assignment_monitoring_local_facts(first_observation_run_id,recorded_run_id,latest_run_id,identity_key,
                        condition_index,kind,fields,unchanged_since) VALUES(?1,?2,?2,?3,?4,?5,?6,?7)
                     ON CONFLICT(first_observation_run_id,identity_key,condition_index) DO UPDATE SET latest_run_id=excluded.latest_run_id",
                    params![streak.first_run,self.run,key,*index as i64,kind,serde_json::to_string(fields)?,
                        (kind == "inactivity").then_some(&streak.since)],
                )?;
            }
            evidence.streaks.insert(*index, streak);
        }
        Ok(())
    }
}

pub(crate) fn activity(db: &SqliteConnection, run: i64) -> Result<Vec<Value>> {
    let mut query = db.prepare(
        "SELECT f.id,f.kind,f.fields,f.unchanged_since,f.recorded_run_id FROM assignment_monitoring_local_facts f
         JOIN assignment_execution_runs seen ON seen.id=?1
         JOIN assignment_execution_runs original ON original.id=f.recorded_run_id
            AND original.policy_id=seen.policy_id AND original.policy_revision=seen.policy_revision
         WHERE seen.state='succeeded' AND seen.code='observation_recorded' AND seen.id BETWEEN f.recorded_run_id AND f.latest_run_id
         ORDER BY f.id LIMIT 50",
    )?;
    let rows = query.query_map([run], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    rows.map(|row| {
        let (id, kind, fields, since, recorded) = row?;
        let message = since.as_ref().map_or_else(
            || "Campo de texto vacío".into(),
            |date| format!("Sin cambios observados desde {date}"),
        );
        Ok(
            json!({"id":id,"kind":kind,"fields":serde_json::from_str::<Value>(&fields)?,
            "unchanged_since":since,"message":message,"recorded_run_id":recorded}),
        )
    })
    .collect()
}
