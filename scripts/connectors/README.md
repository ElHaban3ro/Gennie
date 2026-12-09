# Conectores de Encargos

## Recordatorios de macOS

El conector stdio usa EventKit en macOS 14 o posterior. Compílalo desde la raíz y conserva el ejecutable en una ruta local estable.

```sh
swiftc -parse-as-library scripts/connectors/reminders.swift \
  -Xlinker -sectcreate -Xlinker __TEXT -Xlinker __info_plist \
  -Xlinker scripts/connectors/reminders-info.plist \
  -o /ruta/local/gennie-reminders
```

En **Plugins**, registra un servidor MCP stdio con el ejecutable como comando y descubre el catálogo. La primera lectura requiere el permiso de Recordatorios de macOS. `list_reminder_scopes` enumera nombres e identificadores de cuentas y listas. `read_reminders` recibe `list_id` para una sola lista. `read_reminders_scope` recibe `source_id` para todas las listas de la cuenta elegida, incluidas las que se creen después. Habilita la herramienta que necesite el alcance acordado.

En el encargo, usa el identificador del plugin MCP y su revisión vigente, la ruta autorizada `mcp` y los mismos argumentos en la fuente y la activación. Para vencimientos, usa `identity_field: "id"`, `due_at_field: "due_at"`, `status_field: "status"` y `pending_value: "pending"`. Con destino `chat`, `notify_template` entrega los avisos del calendario al origen. `template_style: "question"` pregunta si el asunto sigue pendiente. Un destino `activity` y `share_with_guide: []` mantienen el seguimiento en el equipo.

La lectura incluye recordatorios pendientes y completados. Devuelve `due_at` en UTC para vencimientos con hora, `{"date":"AAAA-MM-DD"}` para un día completo y `null` cuando falta fecha. Un día completo vence al terminar en la zona del encargo. La cobertura es completa para hasta 500 recordatorios del ámbito, incluidos los completados. Un ámbito inaccesible, inexistente o por encima del límite produce una lectura incompleta y conserva la última referencia comparable.

Para detectar oportunidades de ayuda, combina los vencimientos con `relevant_item`. Usa `title` como asunto, `active_when` con `status: pending` y campos observados como `title`, `notes`, `status`, `due_at` y `list`. Un encargo puede valorar pendientes anteriores con `include_existing` y volver a valorar una entrada sin cambios al alcanzar el plazo `unchanged_after_minutes`. Configura `escalate` para pedir una aclaración, avisar de un cambio importante u ofrecer ayuda según los criterios. Con `use_chat_context`, el Guía puede usar el contexto reciente del chat autorizado para respetar respuestas y aplazamientos.

El identificador corresponde a la copia local de EventKit. Si se recrea la lista o se resincroniza la base con identificadores nuevos, vuelve a seleccionar el ámbito antes de programar. Usa la evidencia del plan para conocer el alcance de las pruebas. [Plan de Encargos](../../docs/plans/proactividad-encargos.md#e1--2026-12-09)

La sonda optativa del calendario usa una lista ficticia real con un recordatorio pendiente vencido con hora y otro pendiente sin fecha. Configura `GENNIE_PROBE_REMINDERS_BINARY` con la ruta del conector, `GENNIE_PROBE_REMINDERS_LIST_ID` con la lista temporal de prueba y `GENNIE_PROBE_REMINDERS_DUE` con su vencimiento esperado en UTC. Tarda unos dos minutos. Comprueba la programación, el aviso fijo en el chat de origen, la reapertura y cero inferencias.

```sh
cargo test -p gennie-backend --locked \
  real_reminders_deadline_reaches_the_origin_after_chat_activation -- --ignored --nocapture
```

## WhatsApp Business Platform

`whatsapp_business.py` es un receptor externo para un número de WhatsApp Business y un remitente expresamente elegido. Guarda en una SQLite propia los mensajes de texto entrantes aceptados. Gennie lee el receptor mediante una conexión MCP de salida. El dashboard sigue escuchando en loopback.

Prepara el receptor con un archivo SQLite dedicado y tres secretos en su entorno, `GENNIE_WHATSAPP_APP_SECRET` de la app de Meta, `GENNIE_WHATSAPP_VERIFY_TOKEN` para el desafío y `GENNIE_WHATSAPP_MCP_TOKEN` para el acceso de lectura. El receptor valida la firma HMAC del webhook antes de guardar y responde con éxito después del commit. Los mensajes de otros ámbitos quedan fuera.

```sh
python3 scripts/connectors/whatsapp_business.py \
  --db /ruta/privada/whatsapp.sqlite3 \
  --account-id ID_CUENTA_BUSINESS --phone-number-id ID_NUMERO \
  --sender bsuid:ID_REMITENTE --port 8765
```

Usa el ID del remitente específico de la cuenta (`bsuid:`) o un teléfono explícito en formato `phone:` seguido de dígitos. En la prueba local el receptor escucha en `127.0.0.1`. Para que Meta pueda entregar, publícalo en infraestructura autorizada con TLS válido y configura `/webhook` como callback del campo `messages`. Protege los secretos y evita registrar el cuerpo de los webhooks o la URL del desafío. [Documentación del callback](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/create-webhook-endpoint)

En **Plugins**, registra la URL HTTPS de `/mcp`, el nombre de la variable de proceso que contiene el token de lectura y habilita `read_whatsapp_messages`. La fuente y la activación usan exactamente los argumentos `account_id`, `phone_number_id` y `sender` del receptor. El plan usa la vía `mcp`, identidad `id` y condición `important_message` con `body_field: "body"`. Si se activa el Guía, comparte únicamente los campos aprobados, como `body` y, si hace falta, `sent_at`.

La cobertura es incremental por ID del mensaje. El receptor pagina hasta 50 mensajes en orden de recepción y conserva el mismo cursor al reiniciarse con la misma base. Gennie confirma el cursor junto con las novedades. Normalmente empieza en la marca actual. `monitoring.include_existing: true` incluye el texto que el receptor ya guardó en ese ámbito. Si se reemplaza la base del receptor, queda visible una lectura incompleta hasta configurar de nuevo el origen. La cobertura empieza con los webhooks que recibe el receptor y se limita a texto de ese remitente.

La sonda con webhooks firmados de prueba y el CLI instalado usa loopback y SQLite temporales.

```sh
PYTHONDONTWRITEBYTECODE=1 GENNIE_PROBE_WHATSAPP_MCP=1 \
  python3 -m unittest discover -s scripts/connectors -p test_whatsapp_business.py -v
```

[Evidencia de E2](../../docs/plans/proactividad-encargos.md#e2--2026-12-09--contrato-y-conector-business)
