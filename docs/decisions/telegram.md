# Telegram en Gennie

## Operación

- Completar `GENNIE_TELEGRAM_BOT_TOKEN` en el `.env` y ejecutar Gennie. El token es opcional, pertenece a Secrets y viaja únicamente al cliente de Telegram. El módulo consulta `getMe` y usa `getUpdates` por HTTPS saliente. Abrir un webhook requiere una decisión distinta.
- Pedir a cada usuario que abra el bot en privado y envíe `/start`. Aprobar o bloquear desde **Ajustes → Telegram → Gestionar usuarios**. Los mensajes enviados antes de la aprobación no se procesan. Los usuarios aprobados pueden escribir texto. Grupos, canales, mensajes de bots y adjuntos quedan fuera de la versión inicial.
- Elegir **Cambiar perfil de respuesta** para asignar un arquitecto Codex dedicado. El predeterminado usa el modelo y el esfuerzo configurados para Gennie con instrucciones propias de Telegram. Un perfil dedicado desactivado o eliminado produce un fallo visible en lugar de cambiarse por otro.
- Si el bot tiene activados los temas privados, `/nuevo Nombre` crea un tema y devuelve su enlace cuando Telegram lo confirma. Los temas creados por el usuario se reconocen al recibir sus mensajes. Un chat sin temas conserva una conversación general y `/nuevo` reinicia su contexto. `/ayuda` muestra el manejo básico. El receptor opera mientras Gennie está abierto.

## Persistencia y aislamiento

Telegram posee usuarios y diario en SQLite. Identifica usuarios por bot e ID numéricos de Telegram. Autoriza el chat privado y conserva el destino original por bot, usuario, chat y tema, incluido el mensaje al que responde. Los nombres y los aliases aparecen en Ajustes. Los temas están limitados a su chat. Si falta la identidad de un tema explícito, se ignora el mensaje.

El worker es serial y respeta el orden de cada destino. Guarda cada actualización antes de avanzar el offset. La restricción única por bot y update evita reprocesar entradas tras una caída. Antes de generar o enviar, reclama el trabajo únicamente si el usuario está aprobado. El bloqueo cancela los mensajes en cola. Una llamada cuyo envío ya empezó puede terminar.

El historial confirmado se recupera por la misma identidad con hasta doce pares y un presupuesto de 24.000 bytes, más la solicitud actual. Bootstrap inyecta esos datos a Codex en una sesión efímera de solo texto. El bot restringe archivos, comandos, control de aplicaciones, búsqueda y MCP y carece de acceso al diario de la TUI. El token de Telegram se excluye del entorno del hijo Codex.

La respuesta se guarda antes del envío. El diario distingue rechazo, entrega confirmada e incertidumbre. Al reabrir se preservan los estados inciertos y se evita repetir inferencia en curso o reenviar una petición cuyo resultado se desconoce. Un límite de ritmo confirmado permite reintentar según `retry_after`. El receptor y su sesión técnica se cierran antes de SQLite. El lock local impide dos receptores sobre la misma base.

## Verificación

El transporte simulado prueba dos usuarios con el mismo número de tema, dos temas de un mismo usuario y un chat general, con reapertura de SQLite y mensajes intercalados. También cubre mensajes duplicados, autorización, destinos exactos, creación de temas e incertidumbre.

API de referencia: [getUpdates](https://core.telegram.org/bots/api#getupdates), [sendMessage](https://core.telegram.org/bots/api#sendmessage), [createForumTopic](https://core.telegram.org/bots/api#createforumtopic).
