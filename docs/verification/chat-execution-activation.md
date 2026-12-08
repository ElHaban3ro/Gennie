# Ejecución desde peticiones naturales del chat

Campaña real del 7 de diciembre de 2026, interfaz de terminal y sesiones existentes de LinkedIn/Gmail. Bot y constructor: `gpt-6.2-sol`, esfuerzo `medium`, según los turnos registrados. No se editaron políticas desde Encargos ni se suministraron recetas de los sitios al constructor. El usuario autorizó leer aunque cambie el estado a leído y agrupar Gmail por conversación; no autorizó envíos externos.

| Petición inicial | Activación | Entrega real, hora de Bogotá | Pausa desde el chat |
| --- | --- | --- | --- |
| Diez conversaciones recientes de LinkedIn, diario a las 08:00 | Necesitó continuación explícita; la primera respuesta terminó antes del constructor | 08:47, ejecución 5, diez conversaciones | Confirmada, revisión 3 |
| Diez conversaciones de Gmail con mensajes sin leer, diario a las 09:00 | Completada desde la petición inicial | 09:06, ejecución 6, diez conversaciones | Confirmada al primer intento tras el informe |
| Hasta diez conversaciones importantes de Gmail, diario a las 18:00, separando acción/información | Completada desde la petición inicial | 09:23, ejecución 7, diez conversaciones | Confirmada al primer intento tras el informe |

Cada horario de entrega se adelantó mediante otra petición natural de prueba, conservando la recurrencia. Cambiarlo no ejecutó la consulta inmediatamente: el temporizador produjo posteriormente una única ocurrencia y el informe llegó al chat de origen. Los tres informes se persistieron sin omitir el resultado de lectura. La ejecución requiere mantener Gennie abierto.

## Fallos conservados y correcciones generales

La primera respuesta de LinkedIn terminó tras un fallo de navegación mientras el constructor seguía trabajando. Se incorporó `plugin_build_wait`, una espera cancelable y restringida al trabajo del chat, para que la conversación pueda completar preparación, vínculo y activación sin una exploración competidora. Los dos casos posteriores de Gmail usaron esta espera y se activaron desde su petición inicial. No hay una repetición posterior de LinkedIn desde cero que permita afirmar activación inicial exitosa en ese sitio.

La primera pausa tras el informe de LinkedIn falló antes de persistir la entrada: el contexto rechazaba sus 1.800 caracteres con el límite anterior de 1.600. Se reprodujo en una regresión y se compartió el límite individual de informes de 6.000, conservando el presupuesto global de 8.000 y el límite de 1.600 para avisos de construcción. Tras corregirlo, la pausa de LinkedIn funcionó y la de Gmail con informe de 2.362 caracteres funcionó sin reiniciar la aplicación.

## Verificación y limpieza

Suite Rust: 614 pruebas correctas, cero fallidas y 71 omitidas; Clippy con `-D warnings`, formato e invariantes correctos. Las pruebas focalizadas comprueban revisiones concurrentes, origen del chat, rechazo de destinatarios arbitrarios, ausencia de ejecución inmediata, pausa, conservación de bloqueos por incertidumbre, espera cancelable y recepción de una nueva entrada después de un informe largo. Esta evidencia controlada complementa las tres entregas reales; no demuestra otros servicios ni funcionamiento con Gennie cerrado.

Tras las pausas se eliminaron los plugins y encargos de prueba mediante las API del producto. Resultado final: cero plugins, cero encargos, cero trabajos de construcción activos y cero políticas de ejecución habilitadas. La interfaz mostró los catálogos vacíos y se cerró la instancia temporal. Se conservan historial y sesiones autenticadas.

La evidencia local detallada está en `.verification/chat-activation/results.json`, con peticiones, IDs de mensajes, trabajos, políticas, ejecuciones, resultado inicial fallido y comprobaciones. Los registros de pruebas y la limpieza final están en el mismo directorio.
