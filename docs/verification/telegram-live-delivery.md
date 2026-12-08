# Entrega de mensajes mientras continúa la generación

Seguimiento del 7 de diciembre de 2026 a la integración compartida de Telegram. En la instancia real se observó una entrada en `processing`, varias respuestas completas ya guardadas en Presence y ninguna salida encolada para ellas. El receptor estaba bloqueado dentro de la llamada al modelo/constructor. Además, el lector solo seleccionaba avisos atribuidos y la cola impedía que una salida pasara delante de su propio ingreso todavía en proceso.

## Corrección

Telegram conserva una única generación en un hilo supervisado mientras su receptor continúa consultando el historial y enviando mensajes. Presence expone todos los mensajes completos del canal, incluidas las respuestas normales, sin deltas ni fragmentos interrumpidos. Cada mensaje/parte se encola una sola vez en el diario existente; el ingreso `processing` no bloquea sus propias salidas. El agregado final devuelto por el modelo no se envía de nuevo. `processed` confirma únicamente el procesamiento del ingreso, sin atribuir entrega a una respuesta que todavía no tenga recibo.

La migración 0003 conserva filas, estados e IDs previos, identifica fragmentos ya encolados y mantiene las entregas inciertas sin reenviarlas. Las respuestas que la versión anterior ya dejó agregadas para su entrega se contrastan durante la recuperación inicial. Los mensajes pendientes del historial pueden recuperarse sin generar otra vez la petición ni repetir el plugin. Cursor y encolado siguen siendo atómicos; el hilo supervisado se cancela y se une antes de cerrar SQLite.

## Evidencia

`confirmed_reply_reaches_telegram_while_generation_is_still_running` ejecuta el bucle receptor con SQLite real y un transporte ficticio. La generación publica un mensaje y espera a que se envíe antes de terminar. La versión anterior falla con «La respuesta confirmada quedó retenida hasta que terminó la generación» en 0,52 segundos; la corregida entrega antes del final y una sola vez, y confirma después el ingreso como procesado.

Las pruebas también comprueban actualización desde 0002 sin repetir respuestas agregadas o inciertas, conservación de fragmentos previos, cancelación/join al cerrar, recuperación sin volver a reclamar el ingreso, mensajes normales junto con informes largos del mismo canal, destinos separados y ausencia de duplicados.

Resultado final: 622 pruebas correctas, cero fallidas y 72 omitidas; Clippy con `-D warnings`, formato, invariantes, diff y compilación correctos. Los registros están en `.verification/telegram-live-delivery/`.

La comprobación del bot real fue de lectura: no se detuvo su instancia ni se repitió su petición de LinkedIn. Las pruebas de envío usaron un transporte ficticio; no se acredita aquí una nueva entrega por la red de Telegram. El binario corregido necesita un nuevo arranque para aplicarse a la instancia que ya estaba ejecutándose.

La actualización de Presence 0023 aplica la [política de segundo plano](background-conversation.md) a los avisos técnicos y entrega cada nuevo mensaje conversacional completo. La regresión conecta el diario real de Presence al receptor con transporte simulado. La generación confirma «Claro, voy a intentarlo de nuevo», espera su entrega y luego confirma la respuesta final. Se comprueban el orden, la cita, el tema y dos recibos distintos. La actualización desde Presence 0022 conserva los cierres históricos y deja fuera los intermedios antiguos.
