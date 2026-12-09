//! Vista local de las revisiones de Encargos y sus valoraciones.
use super::Controller;
use crate::{
    Store,
    monitoring::inference::{self, UsageTotals},
};
use gennie_core::Result;
use serde_json::{Map, Value, json};

impl Controller {
    pub(super) fn proactivity_activity(&self) -> Result<Value> {
        let (mut activity, mut totals) = self.0.store.proactivity_activity()?;
        totals.merge(self.0.runtime.contextual_usage_totals()?);
        activity["totals"] = json!(totals);
        if let Some(reviews) = activity["reviews"].as_array_mut() {
            for review in reviews
                .iter_mut()
                .filter(|review| review["contextual"] == true)
            {
                if let Some(id) = review["id"].as_i64()
                    && let Some(receipt) = self.0.runtime.notice_details(id)?
                {
                    review["assessment"] = json!({
                        "state": receipt["state"],
                        "action": receipt["action"],
                        "guide_state": receipt["guide_state"],
                        "guide_model": receipt["guide_configuration"]["model"],
                        "failed": receipt["failure_code"].is_string(),
                    });
                    if receipt["guide_attempted"] == true {
                        review["guide_usage"] = receipt["guide_advice"].as_object().map_or(json!({}), |advice| {
                            json!({
                                "input_tokens":advice.get("input_tokens"),"output_tokens":advice.get("output_tokens"),
                                "cached_input_tokens":advice.get("cached_input_tokens"),"cost_reported":advice.get("cost_reported"),
                                "cost_estimated":advice.get("cost_estimated"),
                            })
                        });
                    }
                    if receipt["render_attempted"] == true {
                        review["assistant_usage"] = receipt["render_usage"]
                            .as_object()
                            .map_or(json!({}), |_| receipt["render_usage"].clone());
                    }
                }
            }
        }
        Ok(activity)
    }
}

impl Store {
    fn proactivity_activity(&self) -> Result<(Value, UsageTotals)> {
        self.db.with_connection(|db| {
            let mut reviews = db.prepare(
                "SELECT r.id,coalesce(r.started_at,r.scheduled_at),r.state,r.code,
                    json_extract(v.document,'$.assignment.document.title'),
                    coalesce(json_extract(v.document,'$.assignment.document.monitoring.source.name'),
                        CASE WHEN json_array_length(v.document,'$.assignment.document.applications')=1
                            THEN json_extract(v.document,'$.assignment.document.applications[0].name') END,
                        json_extract(v.document,'$.target.function'),
                        json_extract(v.document,'$.target.tool'),'Fuente del encargo'),
                    (SELECT count(*) FROM assignment_monitoring_events e
                        WHERE e.run_id=r.id AND e.kind!='semantic') +
                    (SELECT count(*) FROM assignment_monitoring_local_facts f WHERE f.recorded_run_id=r.id),
                    CASE WHEN r.state='succeeded' AND p.trigger='preparation'
                        AND json_type(v.document,'$.assignment.document.follow_up')='object'
                        AND json_type(v.document,'$.delivery')='object'
                        AND (json_extract(v.document,'$.chat_follow_up')=1
                            OR json_extract(v.document,'$.contextual_notice')=1)
                        THEN 1 ELSE 0 END
                 FROM assignment_execution_runs r
                 JOIN assignment_execution_versions v ON v.policy_id=r.policy_id AND v.revision=r.policy_revision
                 JOIN assignment_execution_policies p ON p.id=r.policy_id
                 WHERE json_type(v.document,'$.assignment.document.monitoring')='object'
                    OR (p.trigger='preparation' AND json_type(v.document,'$.assignment.document.follow_up')='object')
                 ORDER BY r.id DESC LIMIT 12",
            )?;
            let reviews = reviews.query_map([], |r| Ok(json!({
                "id":r.get::<_,i64>(0)?,"at":r.get::<_,String>(1)?,"state":r.get::<_,String>(2)?,
                "code":r.get::<_,Option<String>>(3)?,"title":r.get::<_,String>(4)?,
                "source":r.get::<_,String>(5)?,"findings":r.get::<_,i64>(6)?,
                "contextual":r.get::<_,bool>(7)?,
            })))?.collect::<std::result::Result<Vec<_>, _>>()?;

            let mut guide = db.prepare(
                "WITH recent AS (
                    SELECT id FROM assignment_monitoring_events WHERE kind='semantic' ORDER BY id DESC LIMIT 16
                 ), visible AS (
                    SELECT id FROM recent
                    UNION SELECT event_id FROM assignment_monitoring_work WHERE state='running' AND stage='evaluation'
                 )
                 SELECT e.id,coalesce(r.started_at,r.scheduled_at),
                    json_extract(v.document,'$.assignment.document.title'),
                    json_extract(v.document,'$.assignment.document.monitoring.source.name'),
                    json_extract(v.document,'$.assignment.document.monitoring.conditions['||e.condition_index||'].criteria'),
                    coalesce(w.state,e.evaluation),w.receipt,
                    json_extract(w.decision_activity,'$.provider'),json_extract(w.decision_activity,'$.model'),
                    json_extract(w.decision_activity,'$.status'),
                    CASE WHEN w.state='running' AND json_extract(w.decision_activity,'$.status')='consulting'
                        THEN w.context END,
                    json_extract(w.decision_activity,'$.usage'),
                    CASE WHEN i.state IN ('reserved','finished','unconfirmed')
                        THEN json_object('input_tokens',i.input_tokens,'output_tokens',i.output_tokens) END
                 FROM visible JOIN assignment_monitoring_events e ON e.id=visible.id
                 JOIN assignment_execution_runs r ON r.id=e.run_id
                 JOIN assignment_execution_versions v ON v.policy_id=r.policy_id AND v.revision=r.policy_revision
                 LEFT JOIN assignment_monitoring_work w ON w.event_id=e.id AND w.stage='evaluation'
                 LEFT JOIN assignment_monitoring_inference i ON i.event_id=e.id AND i.kind='llm'
                 ORDER BY e.id DESC",
            )?;
            let guide = guide.query_map([], |r| Ok((
                r.get::<_,Option<String>>(10)?, r.get::<_,Option<String>>(11)?, r.get::<_,Option<String>>(12)?, json!({
                "id":r.get::<_,i64>(0)?,"at":r.get::<_,String>(1)?,"title":r.get::<_,String>(2)?,
                "source":r.get::<_,String>(3)?,"criterion":r.get::<_,Option<String>>(4)?,
                "state":r.get::<_,Option<String>>(5)?,"receipt":r.get::<_,Option<String>>(6)?,
                "provider":r.get::<_,Option<String>>(7)?,"model":r.get::<_,Option<String>>(8)?,
                "decision_status":r.get::<_,Option<String>>(9)?,
            }))))?.map(|row| {
                let (context, usage, assistant, mut entry) = row?;
                if let Some(context) = context {
                    entry["preview"] = json!(preview(&context)?);
                }
                if let Some(usage) = usage {
                    entry["guide_usage"] = serde_json::from_str(&usage)?;
                }
                if let Some(assistant) = assistant {
                    entry["assistant_usage"] = serde_json::from_str(&assistant)?;
                }
                Ok(entry)
            }).collect::<Result<Vec<_>>>()?;

            let mut deadlines = db.prepare(
                "SELECT r.id,d.detected_at,count(*),
                    json_extract(v.document,'$.assignment.document.title'),
                    json_extract(v.document,'$.assignment.document.monitoring.source.name')
                 FROM assignment_monitoring_deadlines d JOIN assignment_execution_runs r ON r.id=d.detected_run_id
                 JOIN assignment_execution_versions v ON v.policy_id=r.policy_id AND v.revision=r.policy_revision
                 WHERE d.detected_at IS NOT NULL GROUP BY r.id,d.detected_at
                 ORDER BY d.detected_at DESC,r.id DESC LIMIT 8",
            )?;
            let deadlines = deadlines.query_map([], |r| Ok(json!({
                "id":r.get::<_,i64>(0)?,"at":r.get::<_,String>(1)?,"count":r.get::<_,i64>(2)?,
                "title":r.get::<_,String>(3)?,"source":r.get::<_,String>(4)?,
            })))?.collect::<std::result::Result<Vec<_>, _>>()?;
            Ok((json!({"reviews":reviews,"guide":guide,"deadlines":deadlines}), inference::monitoring_totals(db)?))
        })
    }
}

// La cola existente ya contiene únicamente los campos autorizados de esta novedad.
// La vista no añade otra copia persistente. La retirada del permiso limpia ese contexto.
fn preview(context: &str) -> Result<Map<String, Value>> {
    Ok(serde_json::from_str::<Map<String, Value>>(context)?
        .into_iter()
        .filter_map(|(field, value)| {
            let text = match value {
                Value::String(text) => {
                    let mut chars = text.chars();
                    let mut excerpt: String = chars.by_ref().take(300).collect();
                    if chars.next().is_some() {
                        excerpt.push('…');
                    }
                    excerpt
                }
                Value::Bool(_) | Value::Number(_) => value.to_string(),
                _ => return None,
            };
            Some((field, Value::String(text)))
        })
        .take(4)
        .collect())
}
