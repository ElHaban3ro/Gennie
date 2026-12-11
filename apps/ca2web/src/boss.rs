use crate::Status;
use gennie_core::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const BOSS_INSTRUCTIONS: &str = include_str!("boss-prompt.txt");

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BossPlan {
    pub status: Status,
    pub summary: String,
    pub origin: Option<String>,
    pub functions: Vec<DelegatedFunction>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DelegatedFunction {
    pub name: String,
    pub objective: String,
}

impl BossPlan {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let plan: Self =
            serde_json::from_slice(bytes).map_err(|_| "Ca2Web Boss no devolvió un plan válido")?;
        if !valid_text(&plan.summary, 2400) {
            return Err("El resumen del plan está vacío o es demasiado largo".into());
        }
        if plan.status == Status::Blocked {
            if plan.origin.is_some() || !plan.functions.is_empty() {
                return Err(
                    "Un plan bloqueado debe indicar el impedimento sin delegar funciones".into(),
                );
            }
            return Ok(plan);
        }
        if plan.origin.as_deref().is_none_or(str::is_empty) || plan.functions.is_empty() {
            return Err("Falta el origen o la lista de funciones del plan".into());
        }
        let mut names = HashSet::new();
        for function in &plan.functions {
            let name = function.name.as_bytes();
            if name.len() > 64
                || !name.first().is_some_and(u8::is_ascii_lowercase)
                || !name
                    .iter()
                    .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
                || !names.insert(&function.name)
                || !valid_text(&function.objective, 4000)
            {
                return Err("El plan tiene una función inválida o duplicada".into());
            }
        }
        Ok(plan)
    }
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty()
        && value.len() <= max
        && value.chars().all(|c| !c.is_control() || c == '\n')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accepts_multiple_functions_and_rejects_duplicate_delegations() -> Result<()> {
        let mut value = json!({
            "status":"ready","summary":"Consultar recordatorios","origin":"https://example.test",
            "functions":[{"name":"listar","objective":"Lista los recordatorios"},{"name":"buscar","objective":"Busca por texto"}],
        });
        assert_eq!(
            BossPlan::decode(&serde_json::to_vec(&value)?)?
                .functions
                .len(),
            2
        );
        value["functions"][1]["name"] = json!("listar");
        assert!(BossPlan::decode(&serde_json::to_vec(&value)?).is_err());
        Ok(())
    }
}
