use crate::Artifact;
use gennie_ca2web::{Check, CheckStatus, Parameter};
use serde_json::Value;
use std::collections::HashSet;

// Solo vive durante la construcción. Los recibos conservan los nombres de los
// parámetros, nunca los argumentos ni los resultados usados en la comparación.
#[derive(Default)]
pub(super) struct Coverage {
    manifest: String,
    implementation: String,
    samples: Vec<(Value, Value)>,
    covered: HashSet<String>,
    repeated: bool,
    verified: bool,
}

impl Coverage {
    pub(super) fn invalidate_success(&mut self, artifact: &Artifact) {
        if self.verified
            && self.manifest == artifact.source
            && artifact.functions[0].implementation.as_deref() == Some(&self.implementation)
        {
            *self = Self::default();
        }
    }

    pub(super) fn compare(
        &mut self,
        artifact: &Artifact,
        parameters: &[Parameter],
        arguments: &Value,
        output: &Value,
        check: &mut Check,
    ) {
        let implementation = artifact.functions[0]
            .implementation
            .as_deref()
            .expect("JavaScript validado");
        if self.manifest != artifact.source || self.implementation != implementation {
            *self = Self {
                manifest: artifact.source.clone(),
                implementation: implementation.to_owned(),
                ..Self::default()
            };
        }
        if let Some((_, previous)) = self.samples.iter().find(|(prior, _)| prior == arguments) {
            if previous != output {
                *self = Self::default();
                check.status = CheckStatus::Inconclusive;
                check.detail = "Los mismos argumentos produjeron resultados distintos. Se descartaron las comparaciones. Comprueba la carga y la estabilidad de la vista antes de repetir las lecturas.".into();
                return;
            }
            self.repeated = true;
        }
        for (prior, result) in &self.samples {
            if result == output {
                continue;
            }
            let mut changes = parameters
                .iter()
                .filter(|p| prior.get(&p.name) != arguments.get(&p.name));
            let Some(parameter) = changes.next() else {
                continue;
            };
            if changes.next().is_some() {
                continue;
            }
            let name = &parameter.name;
            if contrasting(parameter.required, prior.get(name), arguments.get(name)) {
                self.covered.insert(name.clone());
            }
        }
        self.samples.push((arguments.clone(), output.clone()));
        let (covered, pending): (Vec<_>, Vec<_>) = parameters
            .iter()
            .map(|p| p.name.as_str())
            .partition(|name| self.covered.contains(*name));
        let progress = format!(
            "Parámetros comprobados · {} de {}.",
            covered.len(),
            parameters.len()
        );
        let detail = if pending.is_empty() && !self.repeated {
            check.status = CheckStatus::Inconclusive;
            "Se observaron diferencias para todos los parámetros. Repite una lectura ya comprobada con los mismos argumentos y código para confirmar que el resultado es estable. Nunca repitas una escritura.".into()
        } else if pending.is_empty() {
            format!("{progress} {}. {}", covered.join(", "), check.detail)
        } else {
            check.status = CheckStatus::Inconclusive;
            format!(
                "{progress} Falta comprobar el efecto de {}. La muestra coincide, pero hace falta comparar cada argumento por separado con el mismo código y manifiesto.",
                pending.join(", ")
            )
        };
        check.detail = detail.chars().take(1200).collect();
        self.verified = check.status == CheckStatus::Match;
    }
}

fn contrasting(required: bool, left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (Some(a), Some(b)) if required => match (a, b) {
            (Value::String(a), Value::String(b)) => {
                a.trim() != b.trim() && !a.trim().is_empty() && !b.trim().is_empty()
            }
            (Value::Number(a), Value::Number(b)) => a.as_f64() != b.as_f64(),
            _ => a != b,
        },
        (Some(value), None) | (None, Some(value)) if !required => {
            value.as_str().is_none_or(|text| !text.trim().is_empty())
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn required_inputs_need_two_values_and_optional_inputs_need_the_default() {
        assert!(contrasting(true, Some(&json!(1)), Some(&json!(2))));
        assert!(!contrasting(true, Some(&json!(1)), Some(&json!(1.0))));
        assert!(contrasting(true, Some(&json!(false)), Some(&json!(true))));
        assert!(!contrasting(true, Some(&json!("a ")), Some(&json!("a"))));
        assert!(!contrasting(true, Some(&json!("a")), None));
        assert!(!contrasting(false, Some(&json!("a")), Some(&json!("b"))));
        assert!(!contrasting(false, None, Some(&json!("  "))));
        assert!(contrasting(false, None, Some(&json!(0))));
        assert!(contrasting(false, Some(&json!(false)), None));
    }
}
