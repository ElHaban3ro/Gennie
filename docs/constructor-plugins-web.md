# Cómo construye Gennie un plugin web

## Recepción y construcción

1. **El bot recoge el objetivo.** Identifica el sitio, el resultado que pediste y el alcance autorizado. Incorpora los hallazgos anteriores como pistas por comprobar.
2. **Gennie crea el trabajo.** Comprueba los permisos, guarda el objetivo y lo pone en cola. Fija el chat al que volverán los avisos.
3. **El constructor abre su sesión.** Trabaja en un hilo técnico y una pestaña propia de Gennie Web. Si actualiza un plugin, parte de su versión publicada. Si reanuda el mismo trabajo, recupera el candidato y el punto de continuación.
4. **Explora la interfaz oficial.** Inspecciona la página, identifica controles y observa estados de carga. Puede pedir una captura en cualquier momento.
5. **Guarda una receta candidata.** Por ejemplo, abre un catálogo, espera la lista y extrae título, precio y disponibilidad. Guarda revisiones del candidato durante la construcción.
6. **Ejecuta y verifica.** Comprueba que el sitio devuelve lo solicitado, incluidos casos como listas vacías o paginación cuando importan. La evidencia de una función modificada queda asociada a la revisión que se verificó.
7. **Incorpora correcciones del chat.** Gennie guarda tus indicaciones en orden e intenta entregarlas al turno activo o al siguiente. Una indicación pendiente todavía está por aplicar.

## Cuando falla una prueba

8. **Identifica el fallo.** El constructor recibe el código y, cuando están disponibles, el paso, la condición esperada, la señal observada, el plazo y la duración total. Gennie distingue un timeout en Playwright de uno al esperar la respuesta del navegador.
9. **Examina la vista.** Recibe una captura automática si hay una pestaña pertinente. Puede consultar el DOM, tomar otra captura de la vista actual o abrir una imagen registrada en el historial visual.
10. **Retoma la investigación.** Cada turno recibe hasta cinco fallos recientes del candidato. El constructor contrasta el problema con la revisión actual, cambia algo concreto y vuelve a verificar si es seguro. También puede probar otra vía autorizada.
11. **Comprueba los efectos inciertos.** Si la prueba pudo enviar, archivar o modificar algo y el resultado quedó sin confirmar, Gennie protege esa operación contra repeticiones. El constructor y el bot pueden consultar el intento exacto. En los casos de archivo de Gmail con evidencia suficiente, una lectura independiente puede confirmar el efecto.
12. **Sigue por una vía independiente.** Mientras el resultado siga incierto, el constructor puede investigar capacidades independientes. Si el intento queda resuelto, Gennie puede reencolar automáticamente el trabajo que esperaba esa revisión. Si pides expresamente continuar pese a la incertidumbre, el bot puede cerrar el intento como desconocido y conservar la protección de la receta afectada.

## Cuando el constructor cree que debe rendirse

13. **Propone detenerse.** Identifica la capacidad concreta, el resultado que falta, la evidencia y el siguiente paso posible. Puede proponer un bloqueo técnico o pedir una intervención imprescindible, como iniciar sesión o aclarar qué resultado quieres.
14. **El host revisa si todavía hay trabajo.** Un fallo recuperable, una función sin comprobar, observaciones que llegarán en el futuro o el fin del presupuesto de 80 llamadas del turno devuelven el trabajo al constructor. El presupuesto se renueva en el turno siguiente. La construcción carece de un plazo global fijo.
15. **Comprueba la evidencia de agotamiento.** Para declarar agotadas las alternativas, debe identificar un resultado solicitado que siga sin cumplirse, explicar al menos dos vías distintas y aportar hallazgos de investigación pública o el impedimento para investigar.
16. **Comprueba la prueba de interfaz.** Para agotar alternativas o alegar falta de permiso, debe citar observaciones vinculadas a esa capacidad y candidato. Deben incluir inspección del DOM, un intento de captura contextual y exploración de controles. Un error de captura solo acredita que falló esa observación visual.
17. **Abre otro turno de revisión.** Una primera propuesta válida sigue en revisión y el trabajo permanece activo. Gennie intenta obtener una segunda valoración en una sesión separada. Si propone un experimento viable, el constructor debe probarlo y aportar evidencia nueva.
18. **Confirma o descarta la detención.** El constructor debe volver a justificar el mismo impedimento en otro turno. Agotar alternativas o alegar falta de permiso exige además una observación nueva y pertinente. Guardar una nueva revisión del candidato o cambiar de impedimento obliga a revisar la propuesta de nuevo. Estos controles verifican la procedencia y estructura de la evidencia, con el juicio técnico a cargo del constructor.
19. **Guarda el estado y avisa.** Si se acepta la detención, queda **Bloqueado** cuando faltan vías viables o **En espera** cuando hace falta tu intervención. Si persiste un intento web incierto, puede pasar a espera de revisión de ese intento. Gennie conserva el candidato y comunica qué se comprobó, qué quedó pendiente y qué permitiría seguir.

## Otras paradas y cómo se continúa

20. **Fallo transitorio.** Si Gennie identifica una desconexión de Codex, de sus herramientas o el cierre de la pestaña de exploración, conserva el trabajo y programa otro intento en unos cinco minutos. También puede hacerlo si detecta tres turnos seguidos sin herramientas. El navegador ocupado puede producir una espera o un reintento en cola.
21. **Bucle de errores.** Tres fallos seguidos de la misma operación con los mismos argumentos y categoría pueden interrumpir el trabajo. Si los tres piden autenticación, pasa a espera para que puedas iniciar sesión o pedir que explore otra vía.
22. **Interrupción técnica.** Un error técnico sin recuperación identificada, un conflicto con la versión publicada o la pérdida de permisos pueden dejarlo **Interrumpido**. Al volver a abrir Gennie, un reintento programado o un trabajo activo con punto de continuación y sin incertidumbres puede retomar automáticamente. Los demás trabajos interrumpidos requieren continuar de forma explícita.
23. **Respuesta o reanudación.** Una respuesta aceptada en el chat de origen vuelve a poner en cola un trabajo **En espera**. La opción de continuar puede reanudar uno **En espera**, **Bloqueado** o **Interrumpido**. Si quedó sin confirmar la recepción de una instrucción anterior, primero se revisa esa entrega.
24. **Cancelación o nueva generación.** Si cancelas, Gennie detiene el trabajo, conserva la versión publicada y mantiene cualquier revisión pendiente. Volver a generar desde un trabajo bloqueado o cancelado crea otro trabajo. Puede copiar el candidato anterior si coinciden el objetivo, el chat, el sitio, el plugin y la versión base. Después vuelve a verificarlo.

## Publicación y cierre

25. **El constructor declara listo el candidato.** Gennie comprueba las verificaciones vigentes y que los intentos pendientes permitan publicar.
26. **El host promueve o devuelve el candidato.** Si hay algo que corregir, el constructor recibe el motivo en el siguiente turno. Si la versión publicada cambió entretanto, la construcción se interrumpe y conserva el candidato.
27. **El bot informa el resultado.** Tras la promoción, el trabajo queda **Completado**. El chat de origen recibe el aviso y puede consultar sus fallos recientes y el estado actual. Si la entrega del aviso falla, Gennie conserva el evento para reintentarla.

## Modos de captura

- **A petición.** El constructor puede tomar una captura de la vista actual al explorar, probar o investigar.
- **Automática al fallar.** Es el comportamiento predeterminado de las pruebas del candidato. Entrega como máximo una imagen junto al resultado sin activar el historial visual. Si solo existe una pestaña auxiliar vacía, como puede ocurrir al leer Gmail por impresión, conserva el diagnóstico aunque falte la imagen.
- **Historial visual.** La captura continua se activa en Ajustes y añade trabajo de captura y guardado durante el recorrido. Los fallos de recetas y el ciclo de vida de la pestaña de exploración se guardan aunque esté apagada. La ficha de Plugins muestra la evidencia asociada al intento.
- **Inspección de la pestaña fallida.** En modo visible, Gennie deja abierta la última pestaña de prueba que falló y bloquea nuevas solicitudes en ella. Desde la ficha puedes abrir la URL en otra pestaña para volver a cargarla.

## Qué puede mejorar el rendimiento

- **Diagnóstico más rápido.** Un error que identifica el paso y la condición ayuda a decidir si hay que corregir el control, la vista, la espera o la receta completa.
- **Menos repeticiones entre turnos.** Los fallos recientes permiten retomar una hipótesis usando lo que ya ocurrió y dedicar el siguiente intento a comprobar un cambio concreto.
- **Menos capturas durante ejecuciones correctas.** La captura automática al fallar omite el trabajo de generar y guardar un historial en cada paso. Para un fallo intermitente, el historial completo puede aportar una secuencia que una sola imagen no alcanza a mostrar.
- **Ahorro posible en la construcción.** El beneficio esperado está en el tiempo de diagnóstico, las llamadas a herramientas y los reintentos. La velocidad de la página y el tiempo que necesita la propia receta dependen del sitio.

## Qué mostró la comparación aislada

El 9 de diciembre de 2026 se probó una construcción por variante en Books to Scrape, un catálogo público sin inicio de sesión. Cada variante usó su propio perfil de Chromium, SQLite y sesión técnica. En las tres se podía pedir una captura en vivo.

| Variante | Tiempo de construcción | Llamadas a herramientas | Capturas guardadas |
| --- | ---: | ---: | ---: |
| Sin capturas automáticas | 109,58 s | 19 | 0 |
| Historial visual completo | 111,92 s | 21 | 15 |
| Captura automática solo al fallar | 102,30 s | 16 | 0 |

Las tres construcciones publicaron y devolvieron los valores esperados en las dos páginas comprobadas. Ninguna verificación falló durante la construcción. En una prueba adicional con un timeout provocado, el modo solo al fallar devolvió una imagen junto al error y el historial completo dejó tres capturas guardadas, incluida la del fallo.

El modo solo al fallar fue el más rápido en esa muestra y el de menos llamadas a herramientas. Con una ejecución por modo y todas las verificaciones exitosas, queda por medir cuánto ahorra al recuperar construcciones que fallan. Una prueba posterior con Chromium aislado confirmó que el diario identificó el paso de un clic fallido y que la receta corregida pudo verificarse. Esa prueba ejercitó el ejecutor y el diario local.

Referencias técnicas. [Constructor y publicación](decisions/web-plugins.md) · [Diagnóstico y capturas](decisions/browser.md#diagnóstico-de-pasos) · [Diario de intentos](decisions/web-attempts.md)
