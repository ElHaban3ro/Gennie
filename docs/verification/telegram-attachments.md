# Adjuntos de Telegram — 8 de diciembre de 2026

El canal anterior solo entregaba texto aunque el modelo anunciara una captura. Ahora los archivos disponen de envío multipart, catálogo privado y recibos propios en el mismo outbox; el modelo usa herramientas de adjuntos con origen fijado por el host. La recepción conserva medios/documentos y envía imágenes por la modalidad nativa del proveedor. Metadatos técnicos y archivos no se mezclan con el texto visible del usuario.

## Verificación funcional

- Transporte controlado: fotos, documento genérico, vídeo, animación, audio, voz, videomensaje y sticker; payload de producción con datos binarios intactos, destino/tema/cita correctos y captions con entidades seguras.
- Entrada: fotos/documentos/medios/datos compartidos, selección de la foto mayor, miniaturas y álbum reunido en un turno sin incorporar a otro usuario. Imágenes transparentes conservan visibilidad sobre fondo blanco.
- Seguridad: lectura por canal, captura observada sin otorgar lectura global, ruta de otro chat y symlink externo rechazados, destinatario inyectado rechazado, copia independiente del original y detección de cambios del mismo tamaño mediante SHA-256. El separador multipart se comprueba contra los bytes, los campos ya formateados y el nombre ya saneado, con búsqueda acotada.
- Audio: modelo local, original conservado para reenviarlo y transcripción consultable; el lector no transmite su blob al proveedor para ASR remoto.
- Recibos: deduplicación de la misma reserva, entrega confirmada y estados inciertos conservados sin reenvíos automáticos.

## Proveedor real con datos sintéticos

La sonda optativa `cargo test --workspace --locked real_chat_sees_an_image_and_queues_the_requested_attachment -- --ignored --nocapture` usa gpt-6.2-sol/medium con lectura/escritura/comandos/acciones locales desactivados, MCP real, SQLite y archivos privados. Primer turno: identificar una imagen uniforme sin describir su color en la petición; el proveedor respondió «rojo intenso». Segundo turno: pedir que devolviera la misma imagen como foto visible. El modelo utilizó las herramientas reales del catálogo y reservó el archivo; un transporte simulado supervisado entregó sus bytes al destino original y confirmó el recibo antes del resultado final. La sonda exigió tipo Photo, una entrega y contenido idéntico. Resultado: aprobada, 25,06 s.

Un ensayo anterior sin receptor simulado agotó sus 45 segundos esperando un recibo: se conserva en `provider-without-receiver.log`. Después de incorporar el receptor, la primera devolución como documento también pasó (27,70 s, `provider-real.log`); la petición explícita de foto visible se comprobó en `provider-real-photo.log`. El límite de cada sonda es 45 s y sus procesos/temporales se retiran al terminar.

## Alcance y operación

Los HTTP a Telegram se sustituyeron por transporte controlado; no se consumieron updates del bot ni se enviaron imágenes o mensajes a una cuenta real. La visión, los turnos del proveedor y MCP sí se ejecutaron realmente con imágenes sintéticas. No se reinició la instancia personal ni se modificó SQLite personal. El ejecutable compilado carga esta integración al volver a abrir Gennie.

Recibir y reenviar archivos no certifica interpretación de todo formato binario. Los errores y límites se comunican; no se inventan capturas, rutas o entregas. Límites: descarga 20 MiB, subida 50 MiB/foto 10 MiB, caption 1.024 unidades UTF-16, ASR cinco minutos. Para el modelo, vistas hasta 1.600 px/2 MiB y lectura de texto/recursos por páginas. El cliente HTTP conserva nueve segundos por petición.

Los originales están en una carpeta privada junto a SQLite, con metadatos/recibos en 0007; no se insertan sus bytes en SQLite/Presence. No se alteró la política de avisos de inicio/final de trabajos ni se envían automáticamente todas las capturas internas del navegador.

Comprobaciones y logs: `.verification/telegram-attachments/{results.json,workspace.log,clippy.log,build.log,provider-real-photo.log}`. Cierre verificado: 663 pruebas aprobadas, cero fallos y 76 ignoradas; compilación, Clippy con warnings como errores, formato, invariantes y diff correctos.

## Pedido de captura desde Live Mode y desde el chat

En la reproducción real del 8 de diciembre, la llamada anunció una captura sin reservar un adjunto. La respuesta posterior del chat contenía un enlace a un archivo local. Se recuperó la imagen solicitada y Telegram confirmó su entrega como foto al chat privado de origen.

Con la regla de entrega nueva, una prueba aislada del proveedor con WebRTC y voz sintética, y otra por texto, pidieron la misma clase de captura. En ambas se observaron `browser_screenshot`, `chat_attach_file` y `chat_attachment_delivery` en orden, con una imagen y un recibo simulados. Las pruebas del workspace cubren además la restricción del archivo al canal que lo observó. Pasaron 664 pruebas, con 76 omitidas, además de la compilación, formato y Clippy. La recuperación manual de la foto es independiente de la prueba automatizada de los dos flujos.
