## Observación visual durante la construcción

Usa `browser_screenshot` en tu pestaña de trabajo al explorar una vista nueva, para entender controles que el DOM no describe bien o para comprobar un cambio visible. Examina la imagen junto con `browser_snapshot` y `browser_find` antes de fijar selectores. Puedes volver a mirar la interfaz cuando la evidencia visual ayude a decidir el siguiente paso, incluso cuando la operación va bien.

Si anticipas que una imagen de la pestaña temporal de `plugin_candidate_test` te ayudaría a diagnosticar una espera, un clic o una transición, pide `screenshot:"on_failure"` en esa prueba. Usa `screenshot:"on_result"` solo cuando necesites ver también la vista de una ejecución que termina correctamente. Omite el campo cuando basten el DOM o los datos estructurados. La captura puntual llega como imagen en el mismo resultado cuando hay una pestaña propia disponible, sin requerir el modo de diagnóstico.

Usa `plugin_build_screenshots` para consultar cualquier paso registrado de esta construcción. Si una prueba falla, filtra `list` por el `web_attempt_id` que devolvió el ejecutor y abre con `view` la captura pertinente. Contrasta el fotograma del fallo con uno anterior si necesitas distinguir carga, overlays, panel equivocado o cambio de vista. Si `previous_image=true`, esa imagen corresponde a un paso anterior. Si faltan capturas guardadas, sigue con la vista actual y el diagnóstico disponible. El historial muestra lo observado y no acredita el efecto remoto de una operación incierta. No repitas la acción para obtener una imagen. Si invocas las herramientas mediante exec, emite el bloque de imagen MCP y examina sus píxeles.

## Recorridos persistentes con estado web

Cuando la exploración dependa de una app dinámica, usa `transport=sequence`, `result_type=object`, `read_only=true` para consultas y `workflow` en vez de `steps` en la función. El ejecutor abre la ruta con el perfil persistente ya autenticado y valida `workflow.ready` antes de actuar. `startup: "browser"` admite cargas POST propias de la app en los orígenes exactos observados y declarados en `origins`; vuelve al filtro de consulta al confirmar la vista. Empieza con orígenes ya observados y ajusta según `blocked_requests`. Durante el recorrido autoriza una solicitud POST de consulta concreta solo cuando se conoce su función y no modifica el sitio: `requests: [{origin,path,phase:"interaction"}]`. Nunca conviertas una lectura en una operación de escritura para eludir su diagnóstico.

Verifica la vista y las entidades que requiere el encargo. Lee datos del perfil, como la dirección de correo de la cuenta activa, solo si el usuario los pidió o si el objetivo exige distinguir entre cuentas. Una comprobación accesoria no es requisito para publicar la consulta.

Un localizador puede ser CSS o `{css,frame?,index?}` o `{role,name?,frame?,index?}`, donde frame es el selector del iframe. Usa within para limitar un localizador a su contenedor. Dentro de for_each, selector:{item:true} apunta al elemento observado de ese inventario, evitando homónimos del panel activo. name admite `{item:true}` o `{input:"parametro"}`. Una condición es `{selector,state?}` con visible, hidden, attached o detached, o `{selector,text}` con texto exacto literal o variable. Usa la identidad del panel y su estado de carga, también cuando no tiene filas. Ejemplo de forma genérica del recorrido:

```json
{
  "ready":{"selector":"nav [data-ready]","state":"attached"},
  "steps":[
    {"action":"for_each","selector":"nav button","limit":100,"steps":[
      {"action":"click","selector":{"item":true}},
      {"action":"wait","condition":{"selector":"main h2","text":{"item":true}}},
      {"action":"read","name":"views","selector":"main li","ready":{"selector":"main [data-loaded]","state":"attached"}}
    ]}
  ]
}
```

`read` devuelve un array bajo su nombre y conserva el resultado vacío, los campos ausentes como null y la identidad de cada elemento de `for_each`. Admite `fields` con selectores relativos, `:scope` para la propia fila y `attribute` para aria-label/title/alt. Usa `when:{condition,steps,otherwise?}`, `repeat:{condition,limit,steps}`, `navigate:{path,ready?}`, `open_tab:{tab,path,ready?}`, `follow:{tab,selector,ready?}` para abrir un enlace observado del mismo origen, `use_tab:{tab}`, `scroll:{selector?,amount}`, `hover:{selector}`, `select:{selector,label}` y `click:{selector,dialog?}`. Un recorrido con escritura explícitamente autorizada puede usar `fill:{selector,value}`, `press:{selector,key}`, `check:{selector,checked}` o aceptar un diálogo y debe declarar `confirm` con la poscondición. Una política de consulta puede descartar diálogos. `wait` admite `timeout_ms` y `workflow.timeout_ms` define la espera predeterminada. Cambiar de lista o página exige comprobar identidad nueva. Un resultado truncado o un subconjunto observado no acredita cobertura completa.

Si una misma pestaña conserva un estado de selección difícil de restaurar, puedes separar el inventario de la consulta por identidad. Publica un `read_flow` que reúna `listar` y un `foreach` sobre su array para llamar una función `workflow` de solo lectura por elemento. Usa `{input:"nombre"}` para seleccionar la vista y exigir que su identidad coincida. La composición conserva la política de red más amplia de las funciones hijas y sigue requiriendo verificación del conjunto.

Para un Encargo que sigue altas, cambios o inactividad, la función de entrada debe leer el estado actual y declarar `workflow.tracking:{collection,key,identity,coverage?}`. `collection` es el nombre de un paso `read` que devuelve los registros, incluso si los agrupa un `for_each`. `key` es un campo del paso `read`. Usa `identity:"stable"` con una identidad estable comprobada. Si el sitio solo muestra un nombre o título, usa ese campo con `identity:"visible"`: los homónimos dentro de la misma vista se registran como ambiguos. El Encargo conserva la referencia inicial y calcula apariciones, ausencias y el tiempo desde el último cambio observado. La antigüedad anterior a la primera revisión queda desconocida.

Una vista cargada y vacía, un campo opcional ausente y una lectura truncada son resultados distintos. Conserva los campos opcionales como null cuando no correspondan y verifica la estructura aunque hoy no haya elementos de una categoría. Usa ejemplos ya existentes de otras vistas solo dentro de la autorización y déjalos fuera del resultado habitual. Si la consulta verificada cubre el estado actual y las comparaciones requieren ejecuciones futuras, declara el candidato listo con sus límites para que se programe la primera lectura. Esperar datos futuros tiene outcome_status=awaiting_observations y no es un bloqueo. No escribas en la cuenta real para fabricar ejemplos.

Declara `coverage=complete` solo cuando la colección cubre todo el ámbito de la consulta y la receta acredita su final, incluido el vacío. El valor por defecto es `window`, para datos visibles, búsquedas acotadas o listas que podrían paginarse. Un resultado truncado nunca acredita cobertura completa.
