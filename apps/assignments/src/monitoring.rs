//! Contrato persistido de seguimiento. El calendario y el método son los del encargo.
use crate::{Document, method::identifier, text};
use gennie_core::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub mod actions;
pub(crate) mod deadlines;
pub use deadlines::opportunity_deadline;
pub mod inference;
pub(crate) mod local;
pub mod observations;
pub mod work;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Monitoring {
    pub version: Version,
    pub source: Source,
    pub conditions: Vec<Condition>,
    pub options: Vec<Outcome>,
    pub destination: Destination,
    pub share_with_guide: Vec<String>,
    /// Límite de consentimiento de un plan anterior, nunca selección del proveedor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide_provider: Option<GuideProvider>,
    // Permite abrir documentos guardados antes de retirar los cupos diarios.
    #[serde(default, skip_serializing, rename = "inference_budget")]
    pub(super) _legacy_inference_budget: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub approved_actions: Vec<actions::Action>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template_style: Option<TemplateStyle>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub include_existing: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub task_updates: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Version {
    V1,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub name: String,
    pub scope: String,
    pub identity_field: String,
    pub arguments: Value,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Condition {
    Deadline {
        due_at_field: String,
        status_field: String,
        pending_value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notify_before_minutes: Option<u32>,
    },
    Changed {
        field: String,
    },
    EmptyField {
        field: String,
    },
    Inactivity {
        fields: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        after_minutes: Option<u32>,
    },
    ImportantMessage {
        body_field: String,
        criteria: String,
    },
    RelevantItem {
        subject_field: String,
        watch_fields: Vec<String>,
        criteria: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_when: Option<ItemStatus>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unchanged_after_minutes: Option<u32>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        use_chat_context: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ItemStatus {
    pub field: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Record,
    NotifyTemplate,
    Escalate,
    ProposeAction,
    DailyReport,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    Activity,
    Chat,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GuideProvider {
    Jev,
    OpenaiDecisions,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TemplateStyle {
    Notice,
    Question,
}

impl Monitoring {
    pub(crate) fn complete_task_plan(&mut self) -> Result<()> {
        if !self.task_updates {
            return Ok(());
        }
        if self.destination != Destination::Chat || !self.options.contains(&Outcome::NotifyTemplate)
        {
            return Err("El seguimiento de tareas necesita permiso de aviso en el chat".into());
        }
        let mut required = None;
        for condition in &self.conditions {
            if let Condition::Deadline {
                due_at_field,
                status_field,
                pending_value,
                ..
            } = condition
            {
                let due = Condition::Deadline {
                    due_at_field: due_at_field.clone(),
                    status_field: status_field.clone(),
                    pending_value: pending_value.clone(),
                    notify_before_minutes: None,
                };
                if required.as_ref().is_some_and(|prior| prior != &due) {
                    return Err("El resumen de tareas requiere un único criterio de fecha y estado pendiente".into());
                }
                required = Some(due);
            }
        }
        let due = required.ok_or(
            "Define una condición deadline con la fecha y el estado pendiente de las tareas",
        )?;
        if !self.conditions.contains(&due) {
            self.conditions.push(due);
        }
        Ok(())
    }

    pub fn guide_authorized(&self) -> bool {
        !self.share_with_guide.is_empty()
    }

    pub(crate) fn reviews_items(&self) -> bool {
        self.conditions
            .iter()
            .any(|condition| matches!(condition, Condition::RelevantItem { .. }))
    }

    pub(crate) fn revoke_guide(&mut self) {
        self.share_with_guide.clear();
        self.guide_provider = None;
        self.include_existing = false;
        for condition in &mut self.conditions {
            if let Condition::RelevantItem {
                use_chat_context, ..
            } = condition
            {
                *use_chat_context = false;
            }
        }
    }

    pub(crate) fn validate_provider_change(&self, previous: Option<&Self>) -> Result<()> {
        if let Some(previous) = previous.and_then(|plan| plan.guide_provider)
            && self.guide_authorized()
            && self.guide_provider != Some(previous)
        {
            return Err("Actualiza el permiso anterior del Guía desde la ficha del encargo".into());
        }
        Ok(())
    }

    pub fn required_fields(&self) -> BTreeSet<&str> {
        let mut fields = BTreeSet::from([self.source.identity_field.as_str()]);
        fields.extend(self.share_with_guide.iter().map(String::as_str));
        for condition in &self.conditions {
            match condition {
                Condition::Deadline {
                    due_at_field,
                    status_field,
                    ..
                } => {
                    fields.extend([due_at_field.as_str(), status_field.as_str()]);
                }
                Condition::Changed { field } | Condition::EmptyField { field } => {
                    fields.insert(field);
                }
                Condition::Inactivity {
                    fields: monitored, ..
                } => {
                    fields.extend(monitored.iter().map(String::as_str));
                }
                Condition::ImportantMessage { body_field, .. } => {
                    fields.insert(body_field);
                }
                Condition::RelevantItem {
                    subject_field,
                    watch_fields,
                    ..
                } => {
                    fields.insert(subject_field);
                    fields.extend(watch_fields.iter().map(String::as_str));
                }
            }
        }
        fields
    }

    pub(crate) fn validate(&self, document: &Document) -> Result<()> {
        text(&self.source.name, 200, "Fuente del seguimiento")?;
        text(&self.source.scope, 2000, "Ámbito de la fuente")?;
        if !self.source.arguments.is_object() {
            return Err("Los argumentos del ámbito deben ser un objeto JSON".into());
        }
        if document.preparation.interval_minutes.is_none() {
            return Err(
                "El seguimiento necesita una cadencia en preparation.interval_minutes".into(),
            );
        }
        let authorization = document
            .authorization
            .as_ref()
            .ok_or("Falta el permiso de consulta del seguimiento")?;
        if authorization.scope != self.source.scope {
            return Err("El ámbito de la fuente debe coincidir con el alcance autorizado".into());
        }
        if self.conditions.is_empty() || self.conditions.len() > 8 {
            return Err("Define entre una y ocho condiciones de seguimiento".into());
        }
        if self
            .required_fields()
            .iter()
            .any(|field| !identifier(field))
        {
            return Err("Los campos de la fuente deben usar identificadores en minúsculas".into());
        }
        let mut semantic = false;
        let mut item_review = false;
        for (index, condition) in self.conditions.iter().enumerate() {
            if self.conditions[..index].contains(condition) {
                return Err("Las condiciones de seguimiento deben ser distintas".into());
            }
            match condition {
                Condition::Deadline {
                    due_at_field,
                    status_field,
                    pending_value,
                    notify_before_minutes,
                } => {
                    if due_at_field == status_field {
                        return Err(
                            "El vencimiento necesita campos distintos para fecha y estado".into(),
                        );
                    }
                    text(pending_value, 100, "Valor del estado pendiente")?;
                    if notify_before_minutes.is_some_and(|minutes| !(1..=525600).contains(&minutes))
                    {
                        return Err("El aviso previo debe programarse entre un minuto y un año antes del vencimiento".into());
                    }
                }
                Condition::ImportantMessage {
                    body_field,
                    criteria,
                } => {
                    text(criteria, 2000, "Criterios para el Guía")?;
                    if !self.share_with_guide.is_empty()
                        && !self.share_with_guide.contains(body_field)
                    {
                        return Err("El permiso del Guía debe incluir el campo de contenido que debe valorar".into());
                    }
                    semantic = true;
                }
                Condition::RelevantItem {
                    subject_field,
                    watch_fields,
                    criteria,
                    active_when,
                    unchanged_after_minutes,
                    use_chat_context,
                } => {
                    text(criteria, 2000, "Criterios para el Guía")?;
                    if item_review
                        || watch_fields.is_empty()
                        || watch_fields.len() > 20
                        || watch_fields.iter().collect::<BTreeSet<_>>().len() != watch_fields.len()
                        || !watch_fields.contains(subject_field)
                    {
                        return Err("Define una sola condición de revisión de elementos, con el asunto entre los campos observados".into());
                    }
                    if unchanged_after_minutes
                        .is_some_and(|minutes| !(1..=525600).contains(&minutes))
                    {
                        return Err("El plazo de revisión por inactividad debe estar entre un minuto y un año".into());
                    }
                    if let Some(status) = active_when {
                        if !watch_fields.contains(&status.field) {
                            return Err("Incluye el campo que identifica los elementos activos entre los campos observados".into());
                        }
                        text(&status.value, 100, "Estado activo del elemento")?;
                    }
                    if self.guide_authorized() && !self.share_with_guide.contains(subject_field) {
                        return Err("El permiso del Guía debe incluir el asunto de los elementos que revisa".into());
                    }
                    if *use_chat_context
                        && (self.destination != Destination::Chat || !self.guide_authorized())
                    {
                        return Err("Usar el contexto reciente requiere un chat de origen y permiso del Guía".into());
                    }
                    item_review = true;
                    semantic = true;
                }
                Condition::Inactivity {
                    fields,
                    after_minutes,
                } => {
                    if fields.is_empty()
                        || fields.len() > 20
                        || fields.iter().collect::<BTreeSet<_>>().len() != fields.len()
                    {
                        return Err(
                            "La inactividad necesita entre uno y veinte campos distintos".into(),
                        );
                    }
                    if after_minutes.is_some_and(|minutes| !(1..=525600).contains(&minutes)) {
                        return Err(
                            "El plazo de inactividad debe estar entre un minuto y un año".into(),
                        );
                    }
                }
                Condition::Changed { .. } | Condition::EmptyField { .. } => {}
            }
        }
        if self.share_with_guide.len() > 20
            || self.share_with_guide.iter().collect::<BTreeSet<_>>().len()
                != self.share_with_guide.len()
        {
            return Err("El permiso del Guía admite hasta veinte campos distintos".into());
        }
        if self.guide_provider.is_some() && self.share_with_guide.is_empty() {
            return Err("El proveedor del Guía requiere campos compartidos autorizados".into());
        }
        if !semantic
            && (self.include_existing
                || !self.share_with_guide.is_empty()
                || self.options.contains(&Outcome::Escalate)
                || self.options.contains(&Outcome::ProposeAction)
                || self.options.contains(&Outcome::DailyReport)
                || !self.approved_actions.is_empty())
        {
            return Err(
                "Los permisos del Guía y el escalamiento requieren una condición semántica".into(),
            );
        }
        if !self.options.contains(&Outcome::Record)
            || self
                .options
                .iter()
                .enumerate()
                .any(|(index, option)| self.options[..index].contains(option))
            || (self.options.contains(&Outcome::NotifyTemplate)
                && self.destination != Destination::Chat)
            || (self.options.contains(&Outcome::DailyReport)
                && (self.destination != Destination::Chat || !self.guide_authorized()))
            || (self.template_style.is_some() && !self.options.contains(&Outcome::NotifyTemplate))
        {
            return Err("Las opciones deben ser únicas e incluir registrar; un aviso requiere destino de chat".into());
        }
        if (!self.approved_actions.is_empty() || self.options.contains(&Outcome::ProposeAction))
            && self.destination != Destination::Chat
        {
            return Err("Las acciones delegadas necesitan un chat autorizado".into());
        }
        actions::validate_catalogue(&self.approved_actions, authorization)?;
        Ok(())
    }
}

pub(crate) fn schema() -> Value {
    let field = json!({"type":"string","pattern":"^[a-z][a-z0-9_]{0,63}$"});
    let mut due_field = field.clone();
    due_field["description"] = json!(
        "Campo con fecha y hora ISO 8601 o un objeto {date: AAAA-MM-DD} para el día completo en la zona del encargo."
    );
    let condition = |kind, properties: Value, fields: &[&str]| {
        let mut schema = properties;
        schema["kind"] = json!({"const":kind});
        let required = ["kind"]
            .into_iter()
            .chain(fields.iter().copied())
            .collect::<Vec<_>>();
        json!({"type":"object","additionalProperties":false,"properties":schema,"required":required})
    };
    json!({"type":["object","null"],"additionalProperties":false,
        "description":"Seguimiento ejecutable v1. Reutiliza preparation.interval_minutes, method y authorization. Usa empty_field para texto vacío e inactivity para observar los mismos campos durante lecturas comparables. El destino chat se resuelve y comprueba al activar, sin IDs inventados.",
        "required":["version","source","conditions","options","destination","share_with_guide"],
        "properties":{
            "version":{"const":"v1"},
            "source":{"type":"object","additionalProperties":false,"required":["name","scope","identity_field","arguments"],"properties":{
                "name":{"type":"string","minLength":1,"maxLength":200},
                "scope":{"type":"string","minLength":1,"maxLength":2000,"description":"Debe coincidir con authorization.scope."},
                "identity_field":field,
                "arguments":{"type":"object","description":"Parámetros confirmados de la lectura acotada; {} si la función no necesita parámetros. La activación exige este mismo objeto."}
            }},
            "conditions":{"type":"array","minItems":1,"maxItems":8,"uniqueItems":true,"items":{"oneOf":[
                condition("deadline",json!({"due_at_field":due_field,"status_field":field,"pending_value":{"type":"string","minLength":1,"maxLength":100},"notify_before_minutes":{"type":"integer","minimum":1,"maximum":525600,"description":"Avisa con esta anticipación. Omite el campo para avisar al vencer. Configura las dos condiciones para recibir ambos avisos."}}), &["due_at_field","status_field","pending_value"]),
                condition("changed",json!({"field":field}), &["field"]),
                condition("empty_field",json!({"field":field}), &["field"]),
                condition("inactivity",json!({"fields":{"type":"array","minItems":1,"maxItems":20,"uniqueItems":true,"items":field},
                    "after_minutes":{"type":["integer","null"],"minimum":1,"maximum":525600,"description":"Plazo acordado. Si se omite, se registra al confirmar la primera repetición comparable."}}), &["fields"]),
                condition("important_message",json!({"body_field":field,"criteria":{"type":"string","minLength":1,"maxLength":2000}}), &["body_field","criteria"]),
                condition("relevant_item",json!({"subject_field":field,
                    "watch_fields":{"type":"array","minItems":1,"maxItems":20,"uniqueItems":true,"items":field},
                    "criteria":{"type":"string","minLength":1,"maxLength":2000},
                    "active_when":{"type":"object","required":["field","value"],"additionalProperties":false,"properties":{"field":field,"value":{"type":"string","minLength":1,"maxLength":100}},"description":"Selecciona los elementos activos para la primera revisión y la inactividad. También se valora su cierre o reapertura."},
                    "unchanged_after_minutes":{"type":"integer","minimum":1,"maximum":525600},
                    "use_chat_context":{"type":"boolean","default":false,"description":"Comparte con el Guía el contexto reciente de este chat para respetar respuestas y aplazamientos, solo cuando se acuerde expresamente."}}),
                    &["subject_field","watch_fields","criteria"])
            ]}},
            "options":{"type":"array","minItems":1,"maxItems":5,"uniqueItems":true,"contains":{"const":"record"},"items":{"enum":["record","notify_template","escalate","propose_action","daily_report"]},"description":"record guarda en Actividad. notify_template autoriza un aviso contextual en el chat acordado. escalate permite que el Asistente elabore una intervención escogida por Decisions. propose_action crea una propuesta para revisar el alcance con el usuario. daily_report incluye hallazgos importantes en el informe programado."},
            "destination":{"enum":["activity","chat"]},
            "template_style":{"enum":["notice","question",null],"description":"Con notify_template, el valor predeterminado es notice. Usa question si el usuario acordó recibir una pregunta breve sobre cada novedad local."},
            "task_updates":{"type":"boolean","description":"Elige true para seguimiento continuo de tareas solicitado en el chat. Incluye un resumen inicial de pendientes, también sin fecha visible, altas, cambios de fecha y estado, y vencidas. Requiere deadline y notify_template. Para alarmas puntuales o limitadas usa false. No otorga permisos al Guía."},
            "include_existing":{"type":"boolean","default":false,"description":"Permite valorar mensajes o elementos de la primera lectura solo si el usuario lo pidió expresamente."},
            "share_with_guide":{"type":"array","maxItems":20,"uniqueItems":true,"items":field,"description":"Campos que el usuario permite compartir con el Guía configurado en Empleados. Una lista vacía desactiva la valoración remota. Si se escala, el bot recibe esos campos y el contexto de la sesión autorizada."},
            "guide_provider":{"enum":["jev","openai_decisions",null],"deprecated":true,"description":"Permiso anterior. Omítelo al crear un plan y conserva su valor cuando edites un plan anterior. El proveedor se elige en Empleados."},
            "approved_actions":actions::schema()
        }
    })
}
