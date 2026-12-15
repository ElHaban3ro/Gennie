//! Continuación acotada a una lectura verificada del Encargo original.
use gennie_assignments::{
    Method, Record,
    execution::{Controller, chat},
    monitoring::Destination,
};
use gennie_core::Result;
use gennie_db::Database;
use gennie_llm::delegation::Origin;
use serde_json::json;
use std::sync::Arc;

pub(super) fn requested(record: &Record) -> Result<()> {
    let doc = &record.document;
    let plan = doc
        .monitoring
        .as_ref()
        .ok_or("Falta el plan de seguimiento")?;
    if doc.applications.len() != 1
        || doc.applications[0].name != plan.source.name
        || doc.preparation.interval_minutes.is_none()
        || plan.destination != Destination::Chat
        || !plan.approved_actions.is_empty()
        || doc.method.is_some()
    {
        return Err("Para activar al terminar se necesita una sola fuente web de lectura sin método previo, intervalo y destino en este chat".into());
    }
    Ok(())
}

pub(super) fn activate(
    db: &Database,
    store: &gennie_assignments::Store,
    plugins: &gennie_plugins::Controller,
    control: Controller,
    job_id: i64,
    origin: &Origin,
) -> Result<bool> {
    let job = plugins.boss_job(job_id)?;
    let id = job["assignment_id"].as_i64().ok_or("Falta el Encargo")?;
    let record = store.get(id)?;
    let valid = || -> Result<()> {
        if gennie_presence::delegation::origin(db, origin.conversation_id)?.as_ref() != Some(origin)
        {
            return Err("Cambió el chat".into());
        }
        let settings = gennie_employees::runtime_settings_by_id(db, &origin.bot_id)?;
        if !settings.local_actions || !settings.run_commands {
            return Err("Permiso retirado".into());
        }
        Ok(())
    };
    valid()?;
    if job["status"] != "saved"
        || job["generation"]["check"]["status"] != "match"
        || job["instance_id"] != record.instance_id
        || job["source"] != 0
        || record.document.status != gennie_assignments::Status::Active
    {
        return Ok(false);
    }
    let plugin = job["plugin_id"]
        .as_str()
        .ok_or("Falta el plugin")?
        .to_owned();
    let policy_list = control.request(json!({"action":"list","assignment_id":id}))?;
    let policies = policy_list["policies"]
        .as_array()
        .ok_or("Faltan políticas")?;
    if !policies.is_empty() {
        // Si se perdió el acuse de entrega, consultar el recibo sin reactivar una pausa.
        return Ok(policies.iter().any(|p| {
            let config = &p["configuration"];
            p["enabled"] == true
                && p["current"] == true
                && p["state"] == "active"
                && config["trigger"] == "preparation"
                && config["target"]["plugin_id"] == plugin
                && config["delivery"]["conversation_id"] == origin.conversation_id
                && config["delivery"]["epoch"] == origin.epoch
                && config["delivery"]["bot_id"] == origin.bot_id
        }));
    }
    if job["revision"] != record.revision
        || policy_list["runner_active"] != true
        || policy_list["storage_failed"] == true
    {
        return Ok(false);
    }
    requested(&record)?;
    let mut doc = record.document;
    let arguments = doc
        .monitoring
        .as_ref()
        .ok_or("Falta el seguimiento")?
        .source
        .arguments
        .clone();
    let catalogue = plugins.script_catalogue(std::slice::from_ref(&plugin))?;
    let Some(script) = catalogue.first() else {
        return Ok(false);
    };
    if script["revision"] != 1 {
        return Ok(false);
    }
    let functions = script["functions"].as_array().ok_or("Faltan funciones")?;
    let mut readings = functions
        .iter()
        .filter(|f| f["monitoring"].is_object() && f["verified"] == true && f["check"] == "match");
    let Some(f) = readings.next() else {
        return Ok(false);
    };
    if readings.next().is_some()
        || !job["generation"]["functions"]
            .as_array()
            .is_some_and(|proofs| {
                proofs.iter().any(|v| {
                    v["name"] == f["name"]
                        && v["monitoring_replayed"] == true
                        && v["included"] == true
                        && v["check"]["status"] == "match"
                })
            })
    {
        return Ok(false);
    }
    doc.method = Some(Method {
        plugin_id: plugin,
        functions: vec![f["name"].as_str().ok_or("Falta la lectura")?.into()],
    });
    let target = &f["target"];
    if !gennie_assignments::resolve_method(&doc, &catalogue)
        .is_some_and(|r| r["selected"]["target"] == *target)
    {
        return Ok(false);
    }
    plugins.assignment_script(&json!({"plugin_id":target["plugin_id"],"key":target["key"],"function_name":target["function"],"expected_revision":target["revision"],"arguments":arguments}),true,false)?;
    valid()?;
    let scoped = gennie_assignments::proposals::Origin {
        conversation_id: origin.conversation_id,
        epoch: origin.epoch,
    };
    let source: chat::OriginProvider = Arc::new(move || Ok(Some(scoped.clone())));
    let binding = gennie_assignments::tools_with_origin(store.clone(), source.clone());
    let bind = binding
        .iter()
        .find(|t| t.definition["name"] == "assignments_update")
        .ok_or("No hay vinculación")?;
    let bound = (bind.call)(json!({"id":id,"expected_revision":record.revision,"document":doc}))?;
    let bound = &bound["assignment"];
    valid()?;
    let tools = chat::tools(Arc::new(move || Ok(control.clone())), source);
    let activate = tools
        .iter()
        .find(|t| t.definition["name"] == "assignments_execution_activate")
        .ok_or("No hay activación")?;
    let receipt = (activate.call)(
        json!({"assignment":{"id":id,"instance_id":bound["instance_id"],"revision":bound["revision"]},
        "trigger":"preparation","target":target,"arguments":arguments,"expected_policy_revision":0}),
    )?;
    Ok(receipt["execution_activated"] == true
        && receipt["state"] == "active"
        && receipt["enabled"] == true
        && receipt["current"] == true)
}
