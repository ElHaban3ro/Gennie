//! Activación explícita desde el chat; reutiliza el ejecutor y fija el destino en el host.
use super::*;
pub use crate::tools::ScopedOrigin as OriginProvider;
use crate::tools::ScopedOrigin;
use gennie_mcp::Tool;

pub type Provider = Arc<dyn Fn() -> Result<Controller> + Send + Sync>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Activation {
    assignment: Reference,
    expected_policy_revision: u32,
    target: Target,
    arguments: Value,
    trigger: Option<Trigger>,
    #[serde(default = "default_dst")]
    dst: DstPolicy,
    #[serde(default = "skip_missed")]
    misfire: Misfire,
    #[serde(default = "lateness")]
    max_lateness_minutes: u32,
    until: Option<String>,
}
fn default_dst() -> DstPolicy {
    DstPolicy {
        repeated: schedule::RepeatedTime::Earlier,
        missing: schedule::MissingTime::Skip,
    }
}
fn skip_missed() -> Misfire {
    Misfire::SkipMissed
}
fn lateness() -> u32 {
    5
}
fn destination(controller: &Controller, origin: &ScopedOrigin) -> Result<notices::Delivery> {
    let origin =
        origin()?.ok_or("No hay una sesión emisora para activar o consultar la ejecución")?;
    let delivery = controller
        .0
        .runtime
        .notice_origin(Some(origin.conversation_id))?;
    delivery.validate()?;
    if delivery.conversation_id != origin.conversation_id || delivery.epoch != origin.epoch {
        return Err("El chat emisor cambió; vuelve a consultar su estado".into());
    }
    Ok(delivery)
}
fn definition(
    name: &str,
    description: &str,
    properties: Value,
    required: &[&str],
    read_only: bool,
) -> Value {
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},"annotations":{"readOnlyHint":read_only}})
}
pub fn tools(provider: Provider, origin: ScopedOrigin) -> Vec<Tool> {
    let activate = provider.clone();
    let activate_origin = origin.clone();
    let activation = Tool {
        definition: definition(
            "assignments_execution_activate",
            "Activa o reconfigura la ejecución local de un encargo por petición del usuario desde este chat. Una petición aceptada de informe periódico con horario autoriza completar el flujo sin pedir que vaya a Encargos: registra, prepara/verifica, vincula method y activa aquí. Consulta antes assignments_get, el catálogo del plugin y assignments_execution_policies; usa sus revisiones reales. No inventes parámetros ni funciones. El host fija los avisos a esta sesión, no aceptas un destino arbitrario. Reutiliza el horario del documento; esta llamada no ejecuta la función ahora. Para monitoring v1 usa trigger=preparation y exactamente source.arguments. Si falla el preflight, explica los campos o permisos que faltan. Confirma la programación a partir de id, revision, state y next_at del recibo. processing=observing confirma el sondeo y el registro de novedades. Las novedades semánticas se clasifican solo con Decisions, usando el proveedor y los campos autorizados del plan. Solo una intervención elegida puede reservar una redacción. Los hechos y vencimientos se detectan localmente y el Asistente redacta los avisos autorizados para el chat. Si omites trigger, el host usa preparación cuando el documento tenga follow_up o monitoring, y entrega en los demás casos. En un seguimiento nuevo con criterios contextuales el host habilita Decisions por defecto. Al reprogramar conserva el permiso si coinciden la fuente, el alcance y el destino. El recibo indica el permiso en guide_authorized. Para vencimientos y avisos locales, usa monitoring v1 con la fuente y las condiciones acordadas. Para entregas a una hora concreta usa trigger=delivery. Por defecto misfire=skip_missed, retraso máximo=5 minutos, DST=earlier/skip, sin vencimiento. Puedes fijar estas opciones según lo acordado. Confirma activación y próxima fecha solo tras éxito; Gennie debe permanecer abierto. Función no verificada, permisos ausentes, método pendiente o incertidumbre previa impiden activar. No es una herramienta para reconciliar efectos inciertos. Si el constructor sigue trabajando, termina este turno y deja libre el chat. Con Ca2Web Boss, consulta el resultado y vincula la función verificada antes de activar. Usa el target exacto de plugin_script_catalog para JavaScript. No confundas registro o publicación con activación.",
            json!({
                "assignment":{"type":"object","properties":{"id":{"type":"integer","minimum":1},"instance_id":{"type":"string","minLength":32,"maxLength":32},"revision":{"type":"integer","minimum":1}},"required":["id","instance_id","revision"],"additionalProperties":false},
                "expected_policy_revision":{"type":"integer","minimum":0},
                "target":super::target_schema(),
                "arguments":{"type":"object","additionalProperties":true},"trigger":{"enum":["delivery","preparation"]},
                "dst":{"type":"object","properties":{"repeated":{"enum":["earlier","later"]},"missing":{"enum":["skip","shift_forward"]}},"required":["repeated","missing"],"additionalProperties":false},
                "misfire":{"enum":["skip_missed","run_latest"]},"max_lateness_minutes":{"type":"integer","minimum":1,"maximum":1440},"until":{"type":["string","null"]}
            }),
            &[
                "assignment",
                "expected_policy_revision",
                "target",
                "arguments",
            ],
            false,
        ),
        call: Box::new(move |value| {
            let request: Activation = serde_json::from_value(value)?;
            let controller = activate()?;
            let delivery = destination(&controller, &activate_origin)?;
            let trigger = match request.trigger {
                Some(trigger) => trigger,
                None => {
                    let document = controller
                        .0
                        .store
                        .execution_assignment(&request.assignment)?
                        .document;
                    if document.follow_up.is_some() || document.monitoring.is_some() {
                        Trigger::Preparation
                    } else {
                        Trigger::Delivery
                    }
                }
            };
            let mut result = controller.configure_from_chat(Configure {
                // El host aplica el permiso por defecto al guardar una política nueva.
                contextual_notice: false,
                assignment: request.assignment,
                expected_policy_revision: request.expected_policy_revision,
                trigger,
                dst: request.dst,
                target: request.target,
                arguments: request.arguments,
                misfire: request.misfire,
                max_lateness_minutes: request.max_lateness_minutes,
                until: request.until,
                enabled: true,
                delivery: Some(delivery),
            })?;
            result["execution_activated"] = json!(true);
            Ok(result)
        }),
    };
    let read = provider.clone();
    let read_origin = origin.clone();
    let policies = Tool {
        definition: definition(
            "assignments_execution_policies",
            "Consulta las políticas actuales de un encargo antes de activar, cambiar horario o pausar. Devuelve revisiones, estado, próxima fecha y destino lógico, sin resultados ni argumentos privados. delivers_here indica si los avisos van a este chat. Una política current=false no es una programación vigente. Usa expected_policy_revision=0 solo si no existe una política para el trigger elegido. No activa ni ejecuta.",
            json!({"assignment_id":{"type":"integer","minimum":1}}),
            &["assignment_id"],
            true,
        ),
        call: Box::new(move |value| {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Input {
                assignment_id: i64,
            }
            let input: Input = serde_json::from_value(value)?;
            let controller = read()?;
            let delivery = destination(&controller, &read_origin)?;
            let result =
                controller.request(json!({"action":"list","assignment_id":input.assignment_id}))?;
            let rows = result["policies"]
                .as_array()
                .ok_or("Catálogo de políticas inválido")?;
            let rows = rows.iter().map(|p| {
                let reference = &p["configuration"]["assignment"];
                json!({"id":p["id"],"revision":p["revision"],"enabled":p["enabled"],"state":p["state"],"next_at":p["next_at"],"current":p["current"],"running":p["running"],
                    "trigger":p["configuration"]["trigger"],"target":p["configuration"]["target"],"assignment":{"id":reference["id"],"instance_id":reference["instance_id"],"revision":reference["revision"]},
                    "delivers_here":p["configuration"]["delivery"]==json!(delivery),"last_review_at":p["last_review_at"],"last_attempt":p["last_attempt"],"block_reason":p["block_reason"],"plan_version":p["plan_version"],"processing":p["processing"],"guide_authorized":p["guide_authorized"],"next_deadline":p["next_deadline"]})
            }).collect::<Vec<_>>();
            Ok(
                json!({"policies":rows,"runner_active":result["runner_active"],"storage_failed":result["storage_failed"]}),
            )
        }),
    };
    let pause = Tool {
        definition: definition(
            "assignments_execution_pause",
            "Pausa futuras ocurrencias por petición del usuario. Consulta primero las políticas y usa su revisión actual. No deshace ni repite un intento ya enviado y no reconcilia resultados inciertos.",
            json!({"assignment_id":{"type":"integer","minimum":1},"policy_id":{"type":"string"},"expected_revision":{"type":"integer","minimum":1}}),
            &["assignment_id", "policy_id", "expected_revision"],
            false,
        ),
        call: Box::new(move |value| {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Input {
                assignment_id: i64,
                policy_id: String,
                expected_revision: u32,
            }
            let input: Input = serde_json::from_value(value)?;
            let controller = provider()?;
            destination(&controller, &origin)?;
            let listed =
                controller.request(json!({"action":"list","assignment_id":input.assignment_id}))?;
            if !listed["policies"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|p| p["id"] == input.policy_id))
            {
                return Err("La política no pertenece a la instancia actual del encargo".into());
            }
            controller.request(json!({"action":"pause","policy_id":input.policy_id,"expected_revision":input.expected_revision}))
        }),
    };
    vec![activation, policies, pause]
}
