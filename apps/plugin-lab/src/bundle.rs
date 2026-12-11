use crate::{Artifact, ArtifactFormat, GeneratedFunction, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

const LANG: &str = "javascript";
pub const FORMAT: &str = "lab-js-v1";
pub(crate) const OUTPUT_LIMIT: usize = 256 * 1024;

pub(crate) const INSTRUCTIONS: &str = include_str!("construction-prompt.txt");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Bundle {
    format: String,
    id: String,
    name: String,
    description: String,
    origin: String,
    functions: Vec<Routine>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Routine {
    name: String,
    description: String,
    parameters: Value,
    source: String,
}

pub fn checked_source(source: &str) -> Result<&str> {
    if source.trim().is_empty() || source.len() > 96 * 1024 {
        return Err("Cada función necesita un cuerpo JavaScript propio de hasta 96 KiB".into());
    }
    Ok(source)
}

pub fn valid_origin(origin: &str) -> bool {
    let Some((scheme, host)) = origin.split_once("://") else {
        return false;
    };
    matches!(scheme, "https" | "http")
        && !host.is_empty()
        && host.contains(|c: char| c.is_ascii_alphanumeric())
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-.:[]".contains(&c))
}

fn identifier(value: &str) -> bool {
    value.len() <= 64
        && value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

pub(crate) fn decode(data: &[u8]) -> Result<Artifact> {
    if data.len() > OUTPUT_LIMIT {
        return Err("El plugin supera el límite de 256 KiB".into());
    }
    let bundle: Bundle = serde_json::from_slice(data).map_err(
        |_| "La generación debe entregar el JSON del banco con el código de cada rutina",
    )?;
    if bundle.format != FORMAT
        || !identifier(&bundle.id)
        || !valid_origin(&bundle.origin)
        || bundle.name.trim().is_empty()
        || bundle.name.chars().any(char::is_control)
        || bundle.name.chars().count() > 100
        || bundle.functions.is_empty()
    {
        return Err("El manifiesto del banco es inválido".into());
    }
    let mut names = HashSet::new();
    let mut metadata = Vec::new();
    let mut functions = Vec::new();
    for function in bundle.functions {
        checked_source(&function.source)?;
        if !identifier(&function.name)
            || !names.insert(function.name.clone())
            || function.description.trim().is_empty()
            || !function.parameters.is_object()
        {
            return Err("Hay una rutina con nombre, descripción o parámetros inválidos".into());
        }
        let entry = json!({
            "name": function.name, "description": function.description,
            "parameters": function.parameters, "language": LANG
        });
        functions.push(GeneratedFunction {
            name: function.name,
            description: function.description,
            source: serde_json::to_string_pretty(&entry)?,
            implementation: Some(function.source),
            verified: false,
        });
        metadata.push(entry);
    }
    let manifest = json!({
        "format": FORMAT, "id": bundle.id, "name": bundle.name,
        "description": bundle.description, "origin": bundle.origin, "functions": metadata
    });
    Ok(Artifact {
        format: ArtifactFormat::LabJavascript,
        name: bundle.name,
        description: bundle.description,
        source: serde_json::to_string_pretty(&manifest)?,
        functions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_implementation_and_keeps_it_separate_from_manifest() -> Result<()> {
        let mut bundle = json!({
            "format": FORMAT, "id": "local", "name": "Local", "description": "Fixture",
            "origin": "https://example.com", "functions": [
                {"name": "leer", "description": "Lectura", "parameters": {},
                 "source": "return (await browser.read({selector: 'main'})).data;"}
            ]
        });
        let artifact = decode(&serde_json::to_vec(&bundle)?)?;
        assert_eq!(artifact.format, ArtifactFormat::LabJavascript);
        assert!(
            artifact.functions[0]
                .implementation
                .as_deref()
                .unwrap()
                .contains("browser.read")
        );
        assert!(!artifact.source.contains("browser.read"));
        bundle["functions"][0]
            .as_object_mut()
            .unwrap()
            .remove("source");
        bundle["functions"][0]["transport"] = json!("gmail_inbox");
        assert!(decode(&serde_json::to_vec(&bundle)?).is_err());
        Ok(())
    }
}
