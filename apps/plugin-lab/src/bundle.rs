use crate::{Artifact, ArtifactFormat, GeneratedFunction, Result};
use serde_json::json;

const LANG: &str = "javascript";
pub(crate) use gennie_browser::routines::{FORMAT, OUTPUT_LIMIT, checked_source, valid_origin};

pub(crate) const INSTRUCTIONS: &str = include_str!("construction-prompt.txt");

pub(crate) fn decode(data: &[u8]) -> Result<Artifact> {
    decode_for_request(data, None)
}

pub(crate) fn decode_for_request(data: &[u8], name: Option<&str>) -> Result<Artifact> {
    let mut bundle = gennie_browser::routines::decode(data)?;
    if let (Some(name), [function]) = (name, bundle.functions.as_mut_slice()) {
        function.name = name.to_owned();
        bundle.validate()?;
    }
    let mut metadata = Vec::new();
    let mut functions = Vec::new();
    for function in bundle.functions {
        let mut entry = json!({
            "name": function.name, "description": function.description,
            "parameters": function.parameters, "language": LANG
        });
        if let Some(contract) = function.monitoring {
            entry["monitoring"] = serde_json::to_value(contract)?;
        }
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
                 "monitoring":{"identity_field":"id","fields":["id","title"]},
                 "source": "return (await browser.read({selector: 'main'})).data;"}
            ]
        });
        let artifact = decode(&serde_json::to_vec(&bundle)?)?;
        let pinned = decode_for_request(&serde_json::to_vec(&bundle)?, Some("consultar"))?;
        assert_eq!(pinned.script_bundle()?.functions[0].name, "consultar");
        assert_eq!(
            pinned.functions[0].implementation,
            artifact.functions[0].implementation
        );
        assert_eq!(artifact.format, ArtifactFormat::LabJavascript);
        assert!(
            artifact.functions[0]
                .implementation
                .as_deref()
                .unwrap()
                .contains("browser.read")
        );
        assert!(!artifact.source.contains("browser.read"));
        assert_eq!(serde_json::to_value(artifact.script_bundle()?)?, bundle);
        bundle["functions"][0]
            .as_object_mut()
            .unwrap()
            .remove("source");
        bundle["functions"][0]["transport"] = json!("gmail_inbox");
        assert!(decode(&serde_json::to_vec(&bundle)?).is_err());
        Ok(())
    }
}
