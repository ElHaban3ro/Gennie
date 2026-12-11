# Banco de pruebas de plugins

Desde la raíz del checkout abre la consola en una terminal de al menos 58 × 20:

```sh
cargo run --locked -p gennie-plugin-lab-tui
```

- En **Tareas**, **R** genera con Codex independiente y **J** con Gennie. **Intro** abre la ficha. En el historial, **R** repite el intento seleccionado con su método o en paralelo si venía de **Ejecutar todos**. **N** usa la versión actual con Codex independiente y **J** con Gennie. Dentro de un intento, **R** ejecuta el método seleccionado con la misma solicitud. **H** muestra las herramientas y **P** abre el prompt de ese método.
- **Ejecutar todos** (**S**) abre un formulario con el total de lotes y el límite simultáneo. Ambos empiezan en **1**. **Tab** cambia de campo e **Intro** confirma la serie. El banco inicia un lote pendiente cuando se libera una plaza. Durante la generación, **Tab** cambia de lote activo. Cada lote lanza en paralelo Codex independiente, Gennie y Ca2Web. **Esc** cancela los lotes activos y descarta los pendientes. El historial muestra una fila por lote y **Intro** abre la comparación con el resultado y el tiempo de cada método. Cada resultado conserva su propio plugin, prompt y actividad. **←→** cambia la actividad en directo y **Esc** cancela los métodos en curso. La agrupación se registra desde la migración 0010. Los intentos previos conservan su identidad, ya que solo se registraban por método.
- Al terminar una serie de varios lotes, **Probar lotes** (**T**) prueba los intentos de esa serie uno tras otro. Cada método usa la primera función de su manifiesto y los argumentos iniciales sugeridos por el banco. La tabla muestra el estado por lote y método. **Intro** abre el resultado de un lote para revisar las tres columnas y etiquetarlas. **Esc** cancela la prueba activa y deja pendientes las siguientes.
- **Ejecutar Ca2Web** (**C**) inicia el flujo. Al terminar una ejecución individual, el banco abre el intento con el método seleccionado. **Intro** abre las funciones generadas y **L** permite consultar la actividad, el análisis y la comprobación de Ca2Web. **P** muestra las instrucciones de análisis y escritura aplicadas sobre el prompt común.
- **Probar todos** (**T**) aparece cuando se selecciona un intento agrupado en el historial y también al abrirlo. Ejecuta una función guardada por método con los argumentos iniciales que sugiere el banco. Si un método generó varias, usa **←→** para cambiar de columna, **↑↓** para elegir la función e **Intro** para iniciar. Cada columna muestra la respuesta real de su función o el motivo por el que no pudo probarse. Selecciona una columna terminada con **←→** y pulsa **Intro** para abrir su menú flotante. Usa **←→** o **↑↓** para elegir entre Lento, Demasiado lento, No funcionó, Funciona bien y Falta una función. **Intro** marca o quita la etiqueta y guarda el cambio. **Esc** cierra el menú.
- **G** abre el prompt de construcción común desde Tareas o su ficha. **Ctrl+S** guarda el cambio para las próximas generaciones y **Esc** cancela. El historial conserva el prompt completo usado en cada intento.
- Una serie de lotes usa la revisión de la tarea y el prompt común disponibles al confirmar el formulario. Los cambios posteriores se aplican a nuevas series.
- El prompt común pide definir las funciones antes de escribir JavaScript, con nombre, propósito, parámetros y paginación prevista. El plan puede ajustarse según lo observado. La migración 0009 incorpora esta sección a los prompts guardados que todavía no la tengan.
- En **Funciones generadas**, selecciona una función y pulsa **Intro** para ver el manifiesto JSON y su JavaScript en dos paneles. En terminales estrechas se apilan. **Tab** cambia el foco y las flechas desplazan el panel activo. **M** abre el manifiesto a pantalla completa desde la lista. Pulsa **E** y **Ctrl+S** para guardar una edición del código. Editarlo invalida su prueba anterior.
- **T** prepara la prueba individual. **E** edita sus argumentos, **Tab** vuelve a los controles y **R** ejecuta el JavaScript guardado. La pantalla muestra el valor devuelto. **B** abre Gennie Web para iniciar sesión.
- **Esc** vuelve o cancela una operación en curso. **L** abre los eventos operativos guardados de la generación.

## Contrato del banco

Codex independiente, Gennie y Ca2Web tienen el mismo contrato, con independencia del modelo elegido. Cada generación debe entregar un JSON `lab-js-v1` con los metadatos del plugin y el código JavaScript completo de cada función, generado para esa tarea. El banco valida la salida antes de guardarla y registra un intento fallido si falta el código o el JSON incluye referencias a rutinas integradas como `transport`. Guarda el manifiesto y cada cuerpo JavaScript en su propia SQLite. Los artefactos Python y las recetas antiguas siguen disponibles para consulta.

Codex independiente usa `codex exec`. Gennie usa la sesión técnica `BuilderSession` de su Constructor, con un app-server y un hilo aislados. Investiga la interfaz con el navegador, contrasta evidencia y entrega el JSON por `lab_submit`. El banco valida esa entrega y la guarda solo en su SQLite, sin crear trabajos ni publicar plugins de producción. Ambos métodos usan el modelo elegido en `--codex-model`, el prompt común y el mismo ejecutor manual.

`apps/ca2web` contiene los subprompts y el contrato `ca2web-analysis-v1`. El análisis usa el mismo modelo configurado y un MCP con apertura, navegación y captura. Tras capturar la última pestaña navegada, habilita hasta veinte consultas con `browser_find` y `browser_read`. La lectura requiere un selector puntual del documento principal y devuelve como máximo 1024 caracteres de texto. Navegar descarta la evidencia de la vista anterior. Una propuesta viable necesita al menos una comprobación DOM confirmada. Un impedimento documentado mediante captura se puede conservar sin lecturas. Ca2Web analiza y escribe en una única sesión de `codex exec`. Al escribir puede volver a consultar el DOM con el presupuesto restante y conserva en contexto las respuestas del navegador. Entrega un JSON con el análisis, el manifiesto con JavaScript y los argumentos de prueba. El formato del análisis almacenado permanece compatible con los intentos anteriores.

El banco ejecuta una vez la candidata con argumentos válidos en el origen capturado. Deno valida la sintaxis antes de ejecutar el cuerpo y el banco valida los argumentos de cada llamada antes de enviarla al navegador. Para una lista, el análisis puede vincular hasta cinco filas y hasta tres campos por fila con lecturas independientes de la vista capturada. El banco comprueba cantidad, orden y campos, normalizando espacios. Cuando corresponde una revisión semántica, una sesión independiente y sin herramientas comprueba que la evidencia de la ejecución cubra lo solicitado. Una lista sin evidencia completa o con continuación sin ejercitar queda como no concluyente cuando la comparación no demuestra una discrepancia. El cotejo usa la vista observada antes de generar el código, por lo que cambios del sitio durante la generación pueden causar diferencias. No se abre otra página para validar la continuación.

El banco conserva el plan de selectores, el veredicto y su explicación junto al análisis y el plugin. Los valores de la referencia de lista se usan en memoria. La respuesta bruta se muestra en directo cuando cabe en la vista y no se guarda en el historial. Las propuestas anteriores a la migración 0012 y los análisis sin plan de filas se pueden seguir abriendo.

La referencia de la API de ejecución se añade al prompt completo después del texto editable. Las rutinas pueden usar `hover`, `select_option`, `check` y `dialog` para operar menús, desplegables, casillas y diálogos JavaScript. La misma API para cualquier modelo reutiliza la pestaña activa y permite crear, listar, seleccionar y cerrar pestañas propias, incluidas las emergentes. También admite seguir enlaces en la misma pestaña o en una nueva, volver, avanzar, recargar, hacer doble clic y arrastrar un elemento hasta otro. El ámbito de cada prueba solo expone sus propias pestañas del origen declarado y cierra sus pestañas al terminar. Una rutina puede cerrar cada pestaña propia en cuanto termine de usarla.

El banco usa Gennie Web para la exploración y las operaciones de navegador de las rutinas. La exploración abre una pestaña visible cuando se usa el MCP. Al terminar se desconecta el MCP y se cierran sus pestañas de exploración. Cada generación recibe sus propias pestañas. El catálogo y el verificador de recetas del navegador quedan fuera de este flujo. El perfil sigue siendo el de Gennie Web y admite un proceso de Chromium a la vez. Cierra la ventana abierta desde el dashboard antes de abrirla desde el banco. Puedes seleccionar otro perfil con `-- --browser-profile DIRECTORIO`.

La prueba manual usa Deno 2 en PATH y un proceso aparte con acceso directo a archivos, red, entorno y subprocesos denegado. La rutina recibe `args`, `origin` y el objeto `browser`. El banco media sus operaciones en una pestaña visible y cierra las pestañas de la rutina al terminar. Un borde azul resalta temporalmente los elementos visibles de lecturas, búsquedas y esperas. Un borde amarillo marca las acciones dirigidas a un elemento. La exploración durante la generación usa las mismas marcas. La marca **Ejecutada** indica que el código devolvió un valor JSON como resultado técnico. Las excepciones y los objetos con un único campo de texto `error` o `impedimento` cuentan como fallos en la prueba individual, en la comparación y en la prueba automática de Ca2Web. Argumentos y resultados se muestran en la consola, fuera del historial persistido. [Permisos de Deno](https://docs.deno.com/runtime/fundamentals/security/).

## Persistencia

La migración 0013 registra cada ejecución de Probar todos en `comparison_batches` y sus resultados por método en `comparison_results`. Conserva el intento, la función cuando existe, el estado técnico, el tiempo medido y las etiquetas manuales. Repetir la prueba genera otro registro. Desde la migración 0014, cada lote conserva una copia del prompt, modelo, manifiesto, JavaScript y actividad operativa de cada generación, así como el análisis y la comprobación de Ca2Web cuando existen. La prueba ejecuta el JavaScript de esa copia y guarda sus argumentos, el error si falla y la secuencia de operaciones del navegador. La vista SQLite `comparison_dataset` reúne la evidencia y las etiquetas por método. Los lotes históricos conservan las etiquetas originales y tienen campos nuevos vacíos. La respuesta de la función se muestra en la TUI durante la comparación.

Para consultar los 30 lotes más recientes con sus resultados por método:

```sql
SELECT * FROM comparison_dataset
WHERE batch_id IN (SELECT id FROM comparison_batches ORDER BY id DESC LIMIT 30)
ORDER BY batch_id DESC, method;
```

La SQLite independiente se guarda en `~/Library/Application Support/Gennie/plugin-lab/plugin-lab.sqlite3` en macOS. `-- --data-dir DIRECTORIO` selecciona otra ubicación. La migración 0006 añade el formato JavaScript del banco y conserva el historial anterior. La 0007 guarda las ediciones del prompt común en esa misma base. El texto inicial pide devolver pocos datos y ofrecer paginación o iteración acotada para ampliarlos.

Pruebas locales:

```sh
cargo test --locked -p gennie-plugin-lab -p gennie-plugin-lab-tui
```
