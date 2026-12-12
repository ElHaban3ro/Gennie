//! Contrato de la primera fase de Ca2Web. La orquestación vive en el banco.
mod boss;
pub use boss::{BOSS_INSTRUCTIONS, BossPlan, DelegatedFunction};
use gennie_core::Result;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

pub const INSTRUCTIONS: &str = include_str!("analysis-prompt.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ready,
    Blocked,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Analysis {
    pub format: String,
    pub status: Status,
    pub analysis: String,
    pub context: Vec<String>,
    pub function: Option<Function>,
    pub navigation: Vec<String>,
    pub uncertainties: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_check: Option<ListCheck>,
    #[serde(
        default,
        deserialize_with = "read_suggestions",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub suggestions: Vec<Suggestion>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suggestion {
    pub kind: SuggestionKind,
    pub title: String,
    pub benefit: String,
    pub evidence: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionKind {
    Field,
    Function,
}

impl SuggestionKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Field => "Dato opcional",
            Self::Function => "Función posible",
        }
    }
}

fn read_suggestions<'de, D: Deserializer<'de>>(
    input: D,
) -> std::result::Result<Vec<Suggestion>, D::Error> {
    let value = serde_json::Value::deserialize(input)?;
    let serde_json::Value::Array(items) = value else {
        return Ok(Vec::new());
    };
    Ok(items
        .into_iter()
        .filter_map(|item| serde_json::from_value::<Suggestion>(item).ok())
        .filter(|suggestion| {
            [
                (&suggestion.title, 100),
                (&suggestion.benefit, 240),
                (&suggestion.evidence, 240),
            ]
            .into_iter()
            .all(|(text, max)| {
                !text.trim().is_empty()
                    && text.chars().count() <= max
                    && !text.chars().any(char::is_control)
            })
        })
        .take(3)
        .collect())
}

/// Lecturas de referencia de la vista capturada, en orden visual.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListCheck {
    pub result_pointer: String,
    pub rows: Vec<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_type: Option<ListRowType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub empty_selector: Option<String>,
    #[serde(default)]
    pub continuation_pointer: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListRowType {
    Text,
    Object,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Function {
    pub name: String,
    pub purpose: String,
    pub parameters: Vec<Parameter>,
    pub output_fields: Vec<String>,
    pub pagination: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Parameter {
    pub name: String,
    pub r#type: String,
    pub required: bool,
}

pub fn decode(data: &[u8]) -> Result<Analysis> {
    let analysis: Analysis = serde_json::from_slice(data)
        .map_err(|_| "Ca2Web no entregó el JSON de análisis solicitado")?;
    if analysis.format != "ca2web-analysis-v1" || analysis.analysis.trim().is_empty() {
        return Err("El análisis de Ca2Web está incompleto".into());
    }
    match (&analysis.status, &analysis.function) {
        (Status::Ready, Some(function))
            if !analysis.navigation.is_empty()
                && analysis
                    .navigation
                    .iter()
                    .all(|step| !step.trim().is_empty())
                && !function.name.trim().is_empty()
                && !function.purpose.trim().is_empty()
                && !function.output_fields.is_empty()
                && !function.pagination.trim().is_empty() => {}
        (Status::Blocked, None) => {}
        _ => {
            return Err(
                "Falta una función propuesta, su recorrido o la explicación del impedimento".into(),
            );
        }
    }
    if let Some(check) = &analysis.list_check
        && (analysis.status != Status::Ready
            || !valid_pointer(&check.result_pointer)
            || check.continuation_pointer.as_ref().is_some_and(|pointer| {
                pointer.is_empty() || !valid_pointer(pointer) || *pointer == check.result_pointer
            })
            || check.rows.len() > 5
            || match &check.empty_selector {
                Some(selector) => {
                    !check.rows.is_empty() || selector.trim().is_empty() || selector.len() > 1000
                }
                None => check.rows.is_empty(),
            }
            || check.rows.iter().any(|row| {
                !(1..=3).contains(&row.len())
                    || (check.row_type == Some(ListRowType::Text) && row.len() != 1)
                    || !row.keys().eq(check.rows[0].keys())
                    || row.iter().any(|(field, selector)| {
                        field.trim().is_empty()
                            || field.len() > 64
                            || selector.trim().is_empty()
                            || selector.len() > 1000
                    })
            }))
    {
        return Err("La referencia de lista de Ca2Web no cumple el contrato".into());
    }
    Ok(analysis)
}

fn valid_pointer(pointer: &str) -> bool {
    (pointer.is_empty() || pointer.starts_with('/')) && pointer.len() <= 240
}

pub const BUILD_INSTRUCTIONS: &str = include_str!("build-prompt.txt");
pub const CHECK_INSTRUCTIONS: &str = include_str!("check-prompt.txt");

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Blocked,
    BuildFailed,
    NotRun,
    ExecutionFailed,
    TimedOut,
    Interrupted,
    Match,
    Mismatch,
    Inconclusive,
}

impl CheckStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Blocked => "Impedimento observado",
            Self::BuildFailed => "No se pudo generar la rutina",
            Self::NotRun => "Prueba no ejecutada",
            Self::ExecutionFailed => "La rutina falló",
            Self::TimedOut => "Tiempo agotado",
            Self::Interrupted => "Construcción interrumpida",
            Self::Match => "La prueba coincide con el análisis",
            Self::Mismatch => "La prueba difiere del análisis",
            Self::Inconclusive => "Comprobación no concluyente",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub status: CheckStatus,
    pub detail: String,
}

pub fn decode_check(data: &[u8]) -> Result<Check> {
    let check: Check = serde_json::from_slice(data)?;
    if !matches!(
        check.status,
        CheckStatus::Match | CheckStatus::Mismatch | CheckStatus::Inconclusive
    ) || check.detail.trim().is_empty()
        || check.detail.chars().count() > 1200
    {
        return Err("Ca2Web no devolvió una comprobación válida".into());
    }
    Ok(check)
}
