# Telegram conectado al mismo Gennie

Verificación del 7 de diciembre de 2026. Se retiró `reply_in_isolation` del producto: la entrada de Telegram llama a `LlmModule::reply_in_channel`, que conecta por el mismo adaptador `Session`, instrucciones/capacidades y `Launch` MCP configurado para el chat local. El perfil predeterminado completo es el de Gennie, sin desactivar sus permisos. Los Controllers de Browser, Plugins y ejecución siguen siendo los mismos de bootstrap; no se crea otro constructor, navegador o Runner.

Presence conserva un hilo de proveedor por origen de Telegram sin sustituir el hilo local. La entrada y las respuestas usan el mismo ConversationJournal, y los avisos de construcción/ejecución se incorporan al contexto del siguiente turno. Telegram reenvía esos avisos al usuario/chat/tema originales mediante su diario de envíos, con cursor y encolado atómicos, división UTF-16 sin pérdida y sin repetir resultados inciertos.

## Evidencia

- Suite del workspace: 619 pruebas correctas, cero fallidas y 72 omitidas. Clippy con `-D warnings`, formato, invariantes, diff y compilación del binario correctos.
- Proveedor real: `real_channel_uses_shared_mcp_and_resumes_its_thread` pasó en 11,68 segundos con `gpt-6.2-sol`/`medium`. Dos turnos: el primero llamó una vez a una herramienta MCP ficticia de solo lectura con el origen vinculado; el segundo recordó su código al reanudar el mismo hilo sin otra llamada. No cambió `codex_conversation` y limpió el origen al terminar. El primer intento de esta sonda detectó que su diario ficticio carecía del recibo de herramientas; se completó el fixture y se repitió correctamente, sin modificar por ello el adaptador de producción.
- Pruebas controladas: peticiones literales de LinkedIn/Gmail por el adaptador integrado, identidad distinta entre usuarios y temas, informe de 6.000 emojis completo en tres mensajes, ausencia de duplicados, bloqueo de rutas revocadas, contexto posterior a un informe de 6.000 caracteres, chat local intacto y cancelación mientras otro canal ocupa el turno.

La prueba real del proveedor usó una base en memoria y un MCP privado con datos ficticios: no abrió un receptor de Telegram, no envió mensajes externos y no accedió a LinkedIn/Gmail. Esta comprobación no equivale a una nueva campaña completa de informes reales desde Telegram. Los resultados de la campaña anterior desde la terminal están documentados por separado.

El binario quedó compilado; una instancia que ya estuviera abierta necesita reiniciarse para cargarlo. La instancia personal existente no se detuvo durante la verificación. Los registros locales están en `.verification/telegram-shared-chat/`.

El [seguimiento de entrega durante la generación](telegram-live-delivery.md) corrige un fallo posterior observado en el bot real: las respuestas estaban guardadas, pero el receptor esperaba a terminar todo el turno antes de enviarlas. La verificación inicial anterior no cubría esa concurrencia ni acredita por sí sola la entrega de avances mientras trabaja el constructor.
