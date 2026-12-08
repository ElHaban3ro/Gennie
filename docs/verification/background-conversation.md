# Conversación libre e inicio/cierre de trabajos

Cambio solicitado el 7 de diciembre de 2026: un aviso de inicio, otro de finalización o bloqueo y posibilidad de conversar entre medias. Sustituye la entrega de todos los mensajes técnicos implementada en el seguimiento anterior.

La instancia anterior terminó enviando un resumen agregado y once avisos acumulados a las 11:43, hora de Bogotá. Fue una entrega automática de su cola después de terminar el turno, no un envío manual del agente de desarrollo. Esa ráfaga no demuestra que el informe de LinkedIn quedara activo.

## Comportamiento vigente

El bot registra/delega y termina su respuesta de inicio. `plugin_build_wait` ya no se registra entre sus herramientas conversacionales; consultar una tarea o enviar una corrección usa las herramientas rápidas del trabajo existente, sin mantener abierto el turno ni volver a crearlo. El constructor conserva su propio proceso/hilo y su continuidad mientras el chat atiende nuevas peticiones.

Presence guarda los avances como evidencia, pero Telegram selecciona solo la última respuesta confirmada de cada turno explícito, los resultados programados solicitados y los cierres de delegación. Diez avances internos no generan diez notificaciones. Una pregunta intermedia recibe su respuesta normal. Bloqueos, interrupciones o intervención necesaria son resultados finales explícitos, no éxitos fingidos.

Después de publicar, el worker existente de delegaciones puede continuar el encargo en una sesión técnica del bot, con su modelo/esfuerzo y herramientas acotadas de los mismos controladores de Encargos/ejecución. Consulta el catálogo real, vincula únicamente el método y configura la programación ya solicitada. No dispone de navegador, archivos, comandos ni ejecución inmediata de la función. No modifica el hilo conversacional ni inserta peticiones humanas ficticias. La reserva del inbox precede a la operación; recuperar la entrega no vuelve a realizarla.

Solo las preparaciones nuevas procedentes del chat conservan la marca de continuación de Plugins 0011. Una preparación manual desde una ficha o un trabajo histórico no obtiene una activación automática al actualizar. El emparejamiento exige trabajo completado, instancia y revisión vigentes. Los wrappers impiden operar sobre otro encargo/plugin, ampliar su documento o autorización, seleccionar otro destinatario o continuar un encargo pausado. La configuración usa el Controller existente y sus comprobaciones de revisión, calendario e incertidumbre.

## Verificación

- Prueba de selección: inicio, pregunta intermedia y final producen tres mensajes; diez avances de fondo permanecen sin enviar.
- Prueba con proveedor real, `gpt-6.2-sol`/`medium`: dos turnos terminaron mientras una tarea ficticia seguía en estado `running`, con una sola llamada de inicio. Duración: 17,53 segundos.
- Prueba de cierre con proveedor real: vinculó un método y activó una política mediante las herramientas acotadas y el ejecutor real sobre una base en memoria. Cero ejecuciones de la función. Duración: 20,13 segundos.
- Recuperación: un fallo al confirmar la entrega reutiliza la respuesta guardada sin repetir las acciones. Se comprueban también origen, revisión obsoleta, alcance inmutable, pausa, selección del backlog y procedencia chat frente a preparación manual.

Estas pruebas usaron datos/catálogos ficticios. No enviaron mensajes de prueba a Telegram ni repitieron la construcción real de LinkedIn/Gmail. La compilación y la suite completa se registran en `.verification/background-conversation/`. Una instancia que ya esté abierta necesita reiniciarse para cargar el cambio; no se reinició la instancia personal durante la verificación.

Suite final: 629 pruebas correctas, cero fallidas y 73 omitidas; las dos sondas reales anteriores se ejecutaron expresamente por separado. Clippy con `-D warnings`, formato, invariantes, diff y compilación correctos.
