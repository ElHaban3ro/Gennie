//! Decisions elige la intervención y el host compone el aviso con los hechos de la revisión.
use super::*;
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};

#[derive(Serialize)]
pub(super) struct Intervention {
    pub run_id: i64,
    #[serde(skip)]
    pub root_run_id: i64,
    pub delivered_at: String,
    pub action: String,
    pub subject: Option<String>,
    pub message: String,
    pub can_follow_up: Option<bool>,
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
impl Guidance {
    pub fn validate(&self) -> Result<()> {
        if self.recontact_interval_minutes == Some(0) {
            return Err("Intervalo para volver a preguntar no válido".into());
        }
        for (text, max) in [
            (&self.objective, 8000),
            (&self.scope, 2000),
            (&self.decision_guidance, 4000),
        ] {
            if text.trim().is_empty() || text.chars().count() > max || text.contains('\0') {
                return Err("Criterios de aviso no válidos".into());
            }
        }
        if self.signals.len() > 24
            || self
                .signals
                .iter()
                .any(|s| s.trim().is_empty() || s.chars().count() > 500 || s.contains('\0'))
        {
            return Err("Aspectos de seguimiento no válidos".into());
        }
        Ok(())
    }
}
pub struct GuideInvocation {
    pub provider: &'static str,
    pub model: String,
    pub revision: i64,
    pub evaluate: Box<dyn FnOnce(Value, Value) -> Result<Value> + Send>,
}
pub enum EscalationResult {
    Omitted,
    Unconfirmed {
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
    },
    Finished {
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
    },
}
pub trait Guide: Send + Sync {
    fn prepare(&self, update: &Update) -> Result<GuideInvocation>;
    fn permitted(&self, update: &Update) -> Result<bool>;
    fn local_draft_permitted(
        &self,
        _db: &gennie_db::SqliteConnection,
        _update: &Update,
    ) -> Result<bool> {
        Ok(false)
    }
    fn reserve_local_notice(
        &self,
        db: &gennie_db::SqliteConnection,
        update: &Update,
    ) -> Result<bool> {
        self.local_draft_permitted(db, update)
    }
    fn finish_local_draft(
        &self,
        _db: &gennie_db::SqliteConnection,
        _update: &Update,
        _delivered: bool,
    ) -> Result<()> {
        Ok(())
    }
    fn escalation_permitted(
        &self,
        _db: &gennie_db::SqliteConnection,
        _update: &Update,
    ) -> Result<bool> {
        Ok(false)
    }
    fn reserve_escalation(
        &self,
        _db: &gennie_db::SqliteConnection,
        _update: &Update,
    ) -> Result<bool> {
        Ok(false)
    }
    fn finish_escalation(
        &self,
        _db: &gennie_db::SqliteConnection,
        _update: &Update,
        _result: EscalationResult,
    ) -> Result<()> {
        Ok(())
    }
    fn scheduled_report(&self, _update: &Update) -> Result<bool> {
        Ok(false)
    }
}
pub type GuideFactory = Arc<dyn Guide>;
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Record,
    Notify,
    Ask,
    OfferHelp,
}
pub(super) struct Decision {
    pub action: Action,
    pub reason: String,
    pub message: Option<String>,
    pub follow_up_to: Option<i64>,
}
impl Decision {
    fn record(reason: &str) -> Self {
        Self {
            action: Action::Record,
            reason: reason.into(),
            message: None,
            follow_up_to: None,
        }
    }
    pub(super) fn revoked() -> Self {
        Self{action:Action::Record,reason:"El permiso o la configuración de esta valoración cambió antes de continuar. El resultado queda guardado sin un aviso contextual.".into(),message:None,follow_up_to:None}
    }
    fn failure() -> Self {
        Self{action:Action::Record,reason:"No se confirmó una valoración del resultado. Se conserva para consulta, sin repetir la valoración ni enviar un aviso contextual.".into(),message:None,follow_up_to:None}
    }
}
struct Candidate {
    action: Action,
    subject: String,
    observation: Option<Value>,
}

fn observed_entry<'a>(result: &'a Value, item: &Value) -> Option<&'a Value> {
    let key = result["tracking"]["key"].as_str()?;
    let collection = result["tracking"]["collection"].as_str()?;
    let entries = result["data"][collection].as_array()?;
    let rows = match item["group"].as_str() {
        Some(group) => entries.iter().find(|entry| entry["item"] == group)?["data"].as_array()?,
        None => entries,
    };
    let mut matching = rows.iter().filter(|row| row.get(key) == item.get("key"));
    let row = matching.next()?;
    matching.next().is_none().then_some(row)
}

fn choices(update: &Update) -> (Value, BTreeMap<String, Candidate>) {
    let observation = update
        .observation
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    let mut subjects: Vec<_> = observation
        .as_ref()
        .and_then(|value| value["follow_up_comparison"]["items"].as_array())
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let key = notice_fragment(item["key"].as_str()?, 140);
            if key.is_empty() {
                return None;
            }
            let label = match item["group"]
                .as_str()
                .filter(|group| !group.trim().is_empty())
            {
                Some(group) => format!("«{key}» en «{}»", notice_fragment(group, 60)),
                None => format!("«{key}»"),
            };
            let facts = observation
                .as_ref()
                .and_then(|result| observed_entry(result, item))
                .cloned();
            Some((label, facts))
        })
        .take(32)
        .collect();
    if subjects.is_empty() {
        let title = observation
            .as_ref()
            .and_then(|value| value.get("titulo").or_else(|| value.get("title")))
            .and_then(Value::as_str)
            .filter(|title| !title.trim().is_empty())
            .unwrap_or(&update.title);
        let excerpt = update
            .observation
            .as_ref()
            .map(|text| json!(text.chars().take(1800).collect::<String>()));
        subjects.push((format!("«{}»", notice_fragment(title, 140)), excerpt));
    }
    let mut options = serde_json::Map::new();
    options.insert("record".into(), json!("Conservar en silencio cuando no haya una novedad útil, ya se haya respondido o todavía no corresponda insistir."));
    let mut candidates = BTreeMap::new();
    for (index, (subject, observation)) in subjects.iter().enumerate() {
        for (key, action, description) in [
            (
                "notify",
                Action::Notify,
                "Avisar de una novedad o un vencimiento relevante",
            ),
            (
                "ask",
                Action::Ask,
                "Pedir una aclaración que ayude a avanzar y aún no esté respondida",
            ),
            (
                "offer_help",
                Action::OfferHelp,
                "Ofrecer ayuda para el siguiente paso y esperar la elección del usuario",
            ),
        ] {
            let id = if subjects.len() == 1 {
                key.into()
            } else {
                format!("{key}.{}", index + 1)
            };
            options.insert(id.clone(), json!(format!("{description} en {subject}.")));
            candidates.insert(
                id,
                Candidate {
                    action,
                    subject: subject.clone(),
                    observation: observation
                        .as_ref()
                        .filter(|value| value.to_string().len() <= 2500)
                        .cloned(),
                },
            );
        }
    }
    (Value::Object(options), candidates)
}

impl Candidate {
    fn notice(&self, interventions: &[Intervention]) -> Decision {
        let prior = interventions
            .iter()
            .find(|prior| prior.subject.as_deref() == Some(self.subject.as_str()));
        if prior.is_some_and(|notice| notice.can_follow_up == Some(false)) {
            return Decision::record(
                "La observación quedó registrada. El seguimiento de ese mismo asunto todavía no corresponde.",
            );
        }
        if self.action == Action::Record {
            return Decision::record(
                "Decisions eligió conservar la observación sin enviar un aviso.",
            );
        }
        Decision {
            action: self.action,
            reason: "Decisions seleccionó la intervención.".into(),
            message: None,
            follow_up_to: prior.map(|notice| notice.root_run_id),
        }
    }
}

pub(super) fn legacy_subject(message: &str) -> Option<String> {
    message
        .lines()
        .next()?
        .strip_prefix("El Guía señaló ")?
        .strip_suffix(" en la revisión del encargo.")
        .map(str::to_owned)
}

fn advice(value: Value) -> Result<Value> {
    let choice = value["choice"]
        .as_str()
        .ok_or("Decisions no devolvió una elección")?;
    let usage = &value["usage"];
    Ok(
        json!({"choice":choice,"input_tokens":usage["input_tokens"].as_u64(),"output_tokens":usage["output_tokens"].as_u64(),
            "cached_input_tokens":usage["cached_input_tokens"].as_u64(),
            "cost_reported":usage["cost_reported"].as_f64().filter(|n|n.is_finite()&&*n>=0.0),
            "cost_estimated":usage["cost_estimated"].as_f64().filter(|n|n.is_finite()&&*n>=0.0)}),
    )
}
pub(super) fn step(
    store: &Store,
    update: &Update,
    context: &[delegation::ContextMessage],
    bot: &employees::Profile,
    guide: Option<&GuideFactory>,
    render: &impl Fn(
        &Settings,
        &str,
        &str,
        crate::codex::ScopedOutput,
    ) -> Result<(String, crate::codex::ReportedTokens)>,
    closing: &impl Fn() -> bool,
) -> Result<bool> {
    let mut draft = None;
    let mut draft_failure = None;
    let attempt = (|| -> Result<Decision> {
        let criteria = update
            .guidance
            .as_ref()
            .ok_or("Falta consentimiento contextual")?;
        criteria.validate()?;
        if !criteria.use_remote_guide {
            return Ok(Decision::record(
                "La observación quedó en Actividad. Este encargo no autoriza una consulta a Decisions.",
            ));
        }
        delegation::validate_context(context)?;
        let history = store.previous_decisions(update)?;
        let interventions = store.previous_interventions(update)?;
        let state = json!({"criteria":criteria,"assignment":update.title,"scheduled_at":update.scheduled_at,"function_observation":update.observation,"observation_truncated":update.observation_truncated,"origin_context":context,"previous_decisions":history,"previous_interventions":interventions});
        if serde_json::to_vec(&state)?.len() > 256000 {
            return Err("Contexto de valoración demasiado grande".into());
        }
        let guide = match guide {
            Some(g) => g,
            None => {
                store.guide_unavailable(update)?;
                return Err("Guía no disponible".into());
            }
        };
        let (options, mut candidates) = choices(update);
        let advice = {
            let invocation = match guide.prepare(update) {
                Ok(g) => g,
                Err(_) => {
                    store.guide_unavailable(update)?;
                    return Err("Guía no disponible".into());
                }
            };
            store.reserve_guide(update, &invocation)?;
            if !guide.permitted(update)? {
                return Ok(Decision::revoked());
            }
            if closing() {
                return Err("Cierre antes de consultar".into());
            }
            let started = std::time::Instant::now();
            let result = (invocation.evaluate)(state, options)
                .and_then(advice)
                .and_then(|mut receipt| {
                    if receipt["choice"] != "record" {
                        let candidate = receipt["choice"]
                            .as_str()
                            .and_then(|id| candidates.get(id))
                            .ok_or("Decisions devolvió una opción ajena al resultado")?;
                        receipt["subject"] = json!(candidate.subject);
                    }
                    Ok(receipt)
                });
            store.finish_guide(
                update,
                result.as_ref().ok(),
                i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX),
            )?;
            result?
        };
        if !guide.permitted(update)? {
            return Ok(Decision::revoked());
        }
        let chosen = advice["choice"].as_str().ok_or("Falta la opción elegida")?;
        let Some(candidate) = candidates.remove(chosen) else {
            return Ok(Decision::record(
                "Decisions eligió conservar la observación sin enviar un aviso.",
            ));
        };
        let mut decision = candidate.notice(&interventions);
        if decision.action == Action::Record {
            return Ok(decision);
        }
        if closing() || !guide.permitted(update)? {
            return Ok(Decision::revoked());
        }
        if !store.reserve_contextual_draft(update, bot)? || closing() || !guide.permitted(update)? {
            return Ok(Decision::revoked());
        }
        let input = json!({"action":candidate.action,"subject":candidate.subject,
            "observation":candidate.observation,"origin_context":context.iter().rev().take(4).collect::<Vec<_>>()}).to_string();
        let began = std::time::Instant::now();
        let mut usage = crate::codex::ReportedTokens::default();
        match render(
            &bot.settings(),
            super::PROACTIVE_DRAFT_INSTRUCTIONS,
            &input,
            crate::codex::ScopedOutput::Message,
        )
        .and_then(|(text, reported)| {
            usage = reported;
            super::validate_proactive_draft(&text, candidate.action == Action::Ask)
        }) {
            Ok(text) => decision.message = Some(text),
            Err(_) => {
                draft_failure = Some("render_failed");
                decision =
                    Decision::record("La redacción falló. La observación quedó en Actividad.");
            }
        }
        draft = Some((
            i64::try_from(began.elapsed().as_millis()).unwrap_or(i64::MAX),
            usage,
        ));
        if closing() || !guide.permitted(update)? {
            return Ok(Decision::revoked());
        }
        Ok(decision)
    })();
    let (decision, failure) = match attempt {
        Ok(d) => (d, draft_failure),
        Err(_) => (Decision::failure(), closing().then_some("interrupted")),
    };
    let deliver = decision.action != Action::Record;
    store.decide(update, &decision, failure, draft)?;
    Ok(deliver)
}

#[cfg(test)]
mod tests;
