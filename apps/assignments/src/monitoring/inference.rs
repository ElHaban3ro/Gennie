//! Reservas idempotentes y medición de inferencia por novedad del encargo.
use gennie_core::Result;
use gennie_db::{SqliteConnection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Default, Deserialize, Serialize)]
pub struct UsageTotals {
    calls: i64,
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    missing_tokens: i64,
    cost_usd: Option<f64>,
    missing_cost: i64,
    estimated_calls: i64,
}

impl UsageTotals {
    /// Recibe una consulta estática con una fila por llamada y sus medidas opcionales.
    fn read(db: &SqliteConnection, calls: &str) -> Result<Self> {
        Ok(db.query_row(&format!(
            "SELECT count(*),sum(input),sum(output),
                count(CASE WHEN input IS NULL OR output IS NULL THEN 1 END),
                sum(coalesce(reported,estimated)),count(CASE WHEN coalesce(reported,estimated) IS NULL THEN 1 END),
                count(CASE WHEN reported IS NULL AND estimated IS NOT NULL THEN 1 END)
             FROM ({calls})"
        ), [], |r| Ok(Self {
            calls: r.get(0)?, input_tokens: r.get(1)?, output_tokens: r.get(2)?,
            missing_tokens: r.get(3)?, cost_usd: r.get(4)?, missing_cost: r.get(5)?, estimated_calls: r.get(6)?,
        }))?)
    }

    pub fn merge(&mut self, other: Self) {
        fn add<T: std::ops::Add<Output = T>>(a: Option<T>, b: Option<T>) -> Option<T> {
            match (a, b) {
                (Some(a), Some(b)) => Some(a + b),
                (a, b) => a.or(b),
            }
        }
        self.calls += other.calls;
        self.input_tokens = add(self.input_tokens, other.input_tokens);
        self.output_tokens = add(self.output_tokens, other.output_tokens);
        self.missing_tokens += other.missing_tokens;
        self.cost_usd = add(self.cost_usd, other.cost_usd);
        self.missing_cost += other.missing_cost;
        self.estimated_calls += other.estimated_calls;
    }
}

pub(crate) fn monitoring_totals(db: &SqliteConnection) -> Result<UsageTotals> {
    UsageTotals::read(db,
        "SELECT json_extract(w.decision_activity,'$.usage.input_tokens') AS input,
                json_extract(w.decision_activity,'$.usage.output_tokens') AS output,
                json_extract(w.decision_activity,'$.usage.cost_reported') AS reported,
                json_extract(w.decision_activity,'$.usage.cost_estimated') AS estimated
         FROM assignment_monitoring_work w
         LEFT JOIN assignment_monitoring_inference i ON i.event_id=w.event_id AND i.kind='guide'
         WHERE w.stage='evaluation' AND (w.decision_activity IS NOT NULL OR i.state IN ('reserved','finished','unconfirmed'))
         UNION ALL
         SELECT input_tokens,output_tokens,NULL,NULL FROM assignment_monitoring_inference
         WHERE kind='llm' AND state IN ('reserved','finished','unconfirmed')")
}

#[derive(Clone, Copy)]
pub enum Kind {
    Guide,
    Llm,
}

/// Reserva un único intento por novedad y tipo con la conexión del llamante.
pub fn reserve(db: &SqliteConnection, event: i64, kind: Kind) -> Result<bool> {
    let kind = match kind {
        Kind::Guide => "guide",
        Kind::Llm => "llm",
    };
    Ok(db.execute(
        "INSERT INTO assignment_monitoring_inference(event_id,kind,day,state)
         SELECT id,?2,date('now'),'reserved' FROM assignment_monitoring_events WHERE id=?1
         ON CONFLICT(event_id,kind) DO NOTHING",
        params![event, kind],
    )? == 1)
}

pub fn finish_llm(
    db: &SqliteConnection,
    event: i64,
    confirmed: bool,
    input: Option<u64>,
    output: Option<u64>,
) -> Result<()> {
    db.execute(
        "UPDATE assignment_monitoring_inference SET state=?2,input_tokens=?3,output_tokens=?4
         WHERE event_id=?1 AND kind='llm' AND state='reserved'",
        params![
            event,
            if confirmed { "finished" } else { "unconfirmed" },
            input.and_then(|n| i64::try_from(n).ok()),
            output.and_then(|n| i64::try_from(n).ok())
        ],
    )?;
    Ok(())
}

pub fn omit_llm(db: &SqliteConnection, event: i64) -> Result<()> {
    db.execute(
        "INSERT INTO assignment_monitoring_inference(event_id,kind,day,state)
         SELECT id,'llm',date('now'),'omitted' FROM assignment_monitoring_events WHERE id=?1
         ON CONFLICT(event_id,kind) DO UPDATE SET state='omitted'
         WHERE state='reserved'",
        [event],
    )?;
    Ok(())
}

pub(crate) fn activity(db: &SqliteConnection, run: i64) -> Result<Value> {
    let reads: u32 = db.query_row(
        "SELECT count(*) FROM assignment_execution_runs r JOIN assignment_execution_policies p ON p.id=r.policy_id
         WHERE r.id=?1 AND r.started_at IS NOT NULL AND p.trigger='preparation'",
        [run],
        |r| r.get(0),
    )?;
    let guide = db.query_row(
        "SELECT count(CASE WHEN i.state!='budget_exhausted' OR v.decision_activity IS NOT NULL THEN 1 END),
             count(CASE WHEN json_extract(v.decision_activity,'$.status')='chosen' THEN 1 END),
             sum(json_extract(v.decision_activity,'$.usage.input_tokens')),
             sum(json_extract(v.decision_activity,'$.usage.output_tokens')),
             sum(json_extract(v.decision_activity,'$.usage.cached_input_tokens')),
             count(CASE WHEN e.evaluation IS NOT NULL OR v.state IN ('uncertain','cancelled')
                 OR v.receipt IN ('guide_unavailable','guide_credential_missing','guide_provider_not_authorized',
                                  'no_choice','budget_exhausted') THEN 1 END),
             count(CASE WHEN v.state IN ('pending','running') THEN 1 END),
             count(CASE WHEN i.state='budget_exhausted' THEN 1 END)
         FROM assignment_monitoring_events e
         LEFT JOIN assignment_monitoring_work v ON v.event_id=e.id AND v.stage='evaluation'
         LEFT JOIN assignment_monitoring_inference i ON i.event_id=e.id AND i.kind='guide'
         WHERE e.run_id=?1 AND e.kind='semantic'",
        [run], |r| Ok(json!({
            "calls":r.get::<_,u32>(0)?, "decisions":r.get::<_,u32>(1)?,
            "input_tokens":r.get::<_,Option<i64>>(2)?, "output_tokens":r.get::<_,Option<i64>>(3)?,
            "cached_input_tokens":r.get::<_,Option<i64>>(4)?,
            "omitted":r.get::<_,u32>(5)?, "pending":r.get::<_,u32>(6)?,
            "budget_exhausted":r.get::<_,u32>(7)?
        }))
    )?;
    let llm = db.query_row(
        "SELECT count(CASE WHEN i.state IN ('reserved','finished','unconfirmed') THEN 1 END),sum(i.input_tokens),sum(i.output_tokens),
             count(CASE WHEN i.state IN ('budget_exhausted','omitted') OR d.state='cancelled' THEN 1 END),
             count(CASE WHEN ((d.state IN ('pending','running') OR d.receipt='escalation_queued') AND i.state IS NULL)
                 OR i.state='reserved' THEN 1 END),
             count(CASE WHEN i.state='budget_exhausted' THEN 1 END),
             count(CASE WHEN i.state='unconfirmed' OR d.state='uncertain' THEN 1 END)
         FROM assignment_monitoring_events e
         JOIN assignment_monitoring_work d ON d.event_id=e.id AND d.stage='delivery' AND d.action_id IS NULL
         LEFT JOIN assignment_monitoring_inference i ON i.event_id=e.id AND i.kind='llm'
         WHERE e.run_id=?1",
        [run], |r| Ok(json!({
            "calls":r.get::<_,u32>(0)?, "input_tokens":r.get::<_,Option<i64>>(1)?, "output_tokens":r.get::<_,Option<i64>>(2)?,
            "omitted":r.get::<_,u32>(3)?, "pending":r.get::<_,u32>(4)?,
            "budget_exhausted":r.get::<_,u32>(5)?, "unconfirmed":r.get::<_,u32>(6)?
        }))
    )?;
    Ok(json!({"reads":reads,"guide":guide,"llm":llm}))
}
