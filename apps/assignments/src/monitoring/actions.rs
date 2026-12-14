//! El ejecutor toma los parámetros de la acción aprobada a partir de su identificador.
use crate::{Authorization, Document, Route, execution::Target, method::identifier, text};
use gennie_core::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub(super) const OBSERVED_THREAD: &str = "_observed_gmail_thread";

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub id: String,
    pub description: String,
    pub scope: String,
    pub target: Target,
    pub route: Route,
    pub arguments: Value,
    pub recipient: Option<Recipient>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Recipient {
    pub argument: String,
    pub value: String,
}

impl Action {
    pub fn uses_observed_thread(&self) -> bool {
        self.arguments["id"] == json!({"from":"observed_gmail_thread"})
    }

    pub fn validate(&self, authorization: &Authorization) -> Result<()> {
        if !identifier(&self.id) || !authorization.allowed_routes.contains(&self.route) {
            return Err(
                "La acción necesita un identificador y una vía autorizada del encargo".into(),
            );
        }
        self.target.validate()?;
        if !matches!(
            (&self.target, &self.route),
            (Target::Mcp { .. }, Route::Mcp)
                | (Target::Script { .. }, Route::Web)
                | (Target::Web { .. }, Route::Http | Route::Web)
        ) {
            return Err("La vía de la acción no coincide con su función".into());
        }
        text(&self.description, 400, "Acción delegada")?;
        text(&self.scope, 500, "Alcance de la acción delegada")?;
        if !self.arguments.is_object() || serde_json::to_vec(&self.arguments)?.len() > 4096 {
            return Err("La acción necesita parámetros fijos en un objeto JSON acotado".into());
        }
        if self.uses_observed_thread()
            && (self.route != Route::Web
                || !matches!(&self.target, Target::Web { .. })
                || self
                    .arguments
                    .as_object()
                    .is_none_or(|args| args.len() != 1)
                || self.recipient.is_some())
        {
            return Err("La acción por conversación observada exige una función web con solo el parámetro id".into());
        }
        if let Some(recipient) = &self.recipient {
            text(&recipient.value, 300, "Destinatario autorizado")?;
            if !identifier(&recipient.argument)
                || self.arguments[&recipient.argument].as_str() != Some(recipient.value.as_str())
            {
                return Err(
                    "El destinatario de los parámetros no coincide con el autorizado".into(),
                );
            }
        }
        Ok(())
    }
}

pub(crate) fn require_user_approval(
    document: &Document,
    previous: Option<&Document>,
) -> Result<()> {
    let has_actions = document
        .monitoring
        .as_ref()
        .is_some_and(|plan| !plan.approved_actions.is_empty());
    if has_actions
        && !previous.is_some_and(|saved| {
            saved.monitoring == document.monitoring
                && saved.authorization == document.authorization
                && saved.method == document.method
                && saved.preparation == document.preparation
        })
    {
        return Err("Las acciones delegadas y sus condiciones requieren una propuesta aprobada o una edición directa del usuario".into());
    }
    Ok(())
}

pub(super) fn validate_catalogue(actions: &[Action], authorization: &Authorization) -> Result<()> {
    if actions.len() > 6
        || actions
            .iter()
            .map(|action| &action.id)
            .collect::<BTreeSet<_>>()
            .len()
            != actions.len()
    {
        return Err("Admite hasta seis acciones delegadas con identificadores distintos".into());
    }
    for action in actions {
        action.validate(authorization)?;
    }
    Ok(())
}

pub(super) fn schema() -> Value {
    json!({"type":"array","maxItems":6,"description":"Acciones aprobadas por el usuario. Conserva estas entradas al editar desde el chat. Para ampliarlas usa una propuesta.",
    "items":{"type":"object","additionalProperties":false,
        "required":["id","description","scope","target","route","arguments"],
        "properties":{
            "id":{"type":"string","pattern":"^[a-z][a-z0-9_]{0,63}$"},
            "description":{"type":"string","minLength":1,"maxLength":400},
            "scope":{"type":"string","minLength":1,"maxLength":500},
            "target":crate::execution::target_schema(),
            "route":{"enum":["web","http","mcp"]},
            "arguments":{"type":"object"},
            "recipient":{"type":["object","null"],"additionalProperties":false,"required":["argument","value"],
                "properties":{"argument":{"type":"string"},"value":{"type":"string","minLength":1,"maxLength":300}}}
        }
    }})
}
