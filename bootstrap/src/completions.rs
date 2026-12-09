//! Continuación tras publicación: mismos controladores, herramientas acotadas al encargo original.
use gennie_core::Result;
use gennie_db::Database;
use gennie_llm::delegation::{CompletionTools, Origin, Update};
use serde_json::{Value, json};
type Catalogue = Arc<dyn Fn() -> Result<Value> + Send + Sync>;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub(crate) fn factory(
    db: Database,
    assignments: gennie_assignments::Store,
    plugins: gennie_plugins::Controller,
    browser: gennie_browser::Controller,
    execution: Arc<Mutex<Option<gennie_assignments::execution::Controller>>>,
    ready: Arc<AtomicBool>,
) -> gennie_llm::delegation::CompletionFactory {
    Arc::new(move |update, stopping| {
        while !ready.load(Ordering::Acquire) {
            if stopping.load(Ordering::Acquire) {
                return Err("La continuación se está cerrando".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        valid_origin(&db, &update.origin)?;
        let mut offset = 0;
        let mut matched = Vec::new();
        loop {
            let page = assignments.list(offset, 100)?;
            let length = page.len();
            for record in page {
                if record.document.status == gennie_assignments::Status::Active
                    && plugins
                        .preparation_matches(&serde_json::to_value(&record)?, update.job_id)?
                {
                    matched.push(record);
                }
            }
            if length < 100 {
                break;
            }
            offset += 100;
        }
        if matched.len() != 1 {
            return Ok(None);
        }
        let record = matched.pop().expect("Un encargo");
        let control = execution
            .lock()
            .map_err(|_| "Ejecutor inválido")?
            .clone()
            .ok_or("Ejecutor aún no disponible")?;
        let fixed_plugin = update.plugin_id.clone();
        let reader = browser.clone();
        let catalogue: Catalogue = Arc::new(move || {
            reader.call(json!({"method":"plugins","action":"get","plugin_id":fixed_plugin}))
        });
        Ok(Some(tools(
            db.clone(),
            assignments.clone(),
            catalogue,
            control,
            update,
            &record,
        )?))
    })
}
fn valid_origin(db: &Database, origin: &Origin) -> Result<()> {
    if gennie_presence::delegation::origin(db, origin.conversation_id)?.as_ref() != Some(origin) {
        return Err("El origen de la tarea ya no está vigente".into());
    }
    Ok(())
}
fn tools(
    db: Database,
    store: gennie_assignments::Store,
    catalogue: Catalogue,
    control: gennie_assignments::execution::Controller,
    update: &Update,
    record: &gennie_assignments::Record,
) -> Result<CompletionTools> {
    let source = update.origin.clone();
    let fixed = source.clone();
    let origin: gennie_assignments::execution::chat::OriginProvider = Arc::new(move || {
        Ok(Some(gennie_assignments::proposals::Origin {
            conversation_id: fixed.conversation_id,
            epoch: fixed.epoch,
        }))
    });
    let mut tools = gennie_assignments::tools_with_origin(store.clone(), origin.clone());
    tools.retain(|t| {
        matches!(
            t.definition["name"].as_str(),
            Some("assignments_get" | "assignments_update")
        )
    });
    tools.extend(
        gennie_assignments::execution::chat::tools(Arc::new(move || Ok(control.clone())), origin)
            .into_iter()
            .filter(|t| {
                matches!(
                    t.definition["name"].as_str(),
                    Some("assignments_execution_policies" | "assignments_execution_activate")
                )
            }),
    );
    let allowed_revision = Arc::new(Mutex::new(record.revision));
    for tool in &mut tools {
        let db = db.clone();
        let source = source.clone();
        let store = store.clone();
        let id = record.id;
        let instance = record.instance_id.clone();
        let allowed_revision = allowed_revision.clone();
        let plugin = update.plugin_id.clone();
        let name = tool.definition["name"]
            .as_str()
            .ok_or("Herramienta sin nombre")?
            .to_owned();
        let call = std::mem::replace(
            &mut tool.call,
            Box::new(|_| Err("Continuación no preparada".into())),
        );
        tool.call = Box::new(move |v| {
            valid_origin(&db, &source)?;
            let current = store.get(id)?;
            if current.instance_id != instance
                || current.revision
                    != *allowed_revision
                        .lock()
                        .map_err(|_| "Revisión de continuación inválida")?
                || current.document.status != gennie_assignments::Status::Active
            {
                return Err(
                    "El encargo cambió o está pausado; no se continúa automáticamente".into(),
                );
            }
            let supplied = match name.as_str() {
                "assignments_get" | "assignments_update" => v["id"].as_i64(),
                "assignments_execution_policies" => v["assignment_id"].as_i64(),
                _ => v["assignment"]["id"].as_i64(),
            };
            if supplied != Some(id) {
                return Err("La continuación solo puede operar sobre su encargo de origen".into());
            }
            if name == "assignments_update" {
                let mut expected = serde_json::to_value(&current.document)?;
                expected["method"] = v["document"]["method"].clone();
                if expected != v["document"] || v["document"]["method"]["plugin_id"] != plugin {
                    return Err("La continuación solo puede vincular el método publicado, sin ampliar intención ni permisos".into());
                }
            }
            if name == "assignments_execution_activate" && v["target"]["plugin_id"] != plugin {
                return Err("El destino no corresponde al plugin completado".into());
            }
            let result = call(v)?;
            if name == "assignments_update" {
                let revision = result["assignment"]["revision"]
                    .as_u64()
                    .ok_or("No se confirmó la vinculación del método")?;
                *allowed_revision
                    .lock()
                    .map_err(|_| "Revisión de continuación inválida")? = u32::try_from(revision)?;
            }
            Ok(result)
        });
    }
    let origin_db = db;
    let origin_source = source;
    tools.push(gennie_mcp::Tool{definition:json!({"name":"completed_plugin_get","description":"Consulta el catálogo y verificaciones del único plugin recién publicado. Solo lectura; no ejecuta funciones.","inputSchema":{"type":"object","properties":{},"additionalProperties":false},"annotations":{"readOnlyHint":true}}),call:Box::new(move |_|{valid_origin(&origin_db,&origin_source)?;catalogue()})});
    let mut registry = gennie_mcp::Registry::default();
    registry.register(tools)?;
    Ok(CompletionTools {
        registry,
        context: json!({"assignment":record,"plugin_id":update.plugin_id,"job_id":update.job_id,"instruction":"Consulta el catálogo real y el encargo. Vincula únicamente el método verificado. Para monitoring v1 usa trigger=preparation y los argumentos exactos de monitoring.source.arguments. Si faltan campos, comunica el impedimento; si processing=observing, confirma el sondeo y el registro de novedades. Los avisos locales se rigen por notify_template y el destino acordado. Las novedades semánticas pueden valorarse con el proveedor y los campos autorizados del plan. Si es un encargo anterior y tiene follow_up y una cadencia en preparation.interval_minutes, elige la función de lectura verificada que declare workflow.tracking cuando el objetivo incluya comparar observaciones. Activa trigger=preparation para iniciar el historial aunque hoy falten ejemplos. Usa trigger=delivery para una entrega a hora acordada. Completa solo la programación ya solicitada y autorizada; no hagas consultas a la cuenta ahora."}),
    })
}

#[cfg(test)]
#[path = "completions_tests.rs"]
mod tests;
