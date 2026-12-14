# Ca2Web Boss y Ca2Web en páginas simples y complejas

**12 de diciembre de 2026 · macOS ARM64 · backend local de Gennie**

Se ampliaron las pruebas con 20 URL públicas de 16 orígenes. Se volvieron a importar los 31 paquetes de la [campaña anterior](ca2web-public.md) y se tomaron nuevas referencias de esas páginas. El conjunto reúne 51 URL de 36 orígenes y 52 funciones. Una misma página puede intervenir en varias pruebas. Los intentos de reparación y las regeneraciones no aumentan esa cifra.

## Cómo se comprobó la generación

El controlador recibió el encargo en español mediante `script_generate_boss`. Ca2Web Boss hizo el plan y delegó las funciones en Ca2Web. Se usaron Codex con `gpt-6.2-sol`, Gennie Web y Deno. Cada operación usó un catálogo SQLite y un perfil de prueba. Las lecturas públicas no habilitaron interacciones de escritura. El único ejercicio de edición usó un tablero local con filas ficticias.

Para cada encargo nuevo se pidieron dos textos y la suma de sus longitudes después de normalizar espacios y aplicar la opción de mayúsculas. Un Chromium independiente obtuvo los valores de referencia con selectores que no se entregaron al constructor. El verificador exige un plan de una función, coincidencia en la prueba seleccionada, paquete guardado, lectura real y resultados correctos en ambos campos y en el cálculo. Para la reimportación compara también el paquete antes y después de guardarlo y prueba `uppercase: false` además del valor por defecto y `true`.

| Tipo de página | Casos | Comprobación |
|---|---|---|
| Texto y enlaces | `intro`, `novel`, `rust_book`, `python_es` | Elegir el cuerpo o una sección concreta, eliminar anclas de navegación y respetar el recorte pedido. |
| Estado HTTP intencional | `missing` | Confirmar HTTP 404 y leer el contenido de la página de demostración. |
| Carga por JavaScript | `delayed`, `ajax_table`, `todos` | Esperar citas y filas reales, distinguir el estado inicial sin tareas de un fallo de carga. |
| Documentos anidados | `nested`, `turtles`, `embeds`, `shadow` | Distinguir el marco correcto, recorrer marcos clásicos anidados y leer contenido proyectado en Shadow DOM. |
| Cambio de vista | `pricing`, `pages`, `lazy` | Seguir el enlace de detalle, pasar de una página a la siguiente o desplazarse hasta la cita 11. La actividad debe acreditar la acción. |
| Tablas y navegación compleja | `complex_table`, `matrix`, `calendar`, `languages`, `leaflet` | Separar títulos de tabla, países sin agregados, encabezados, idiomas en orden del DOM y texto ajeno al mapa. |

Los [casos reproducibles](../../scripts/probes/ca2web/extended.mjs) contienen las URL, los objetivos y las rutas de referencia. En la primera ronda pasaron 20 de 20 encargos y 40 ejecuciones posteriores a la creación. De 41 pruebas internas, 37 coincidieron, tres fueron no concluyentes y una falló al ejecutarse. La primera versión de la lectura diferida necesitó una segunda prueba. Los reintentos forman parte del resultado.

En un encargo adicional, `domain`, la versión servida de Example.org no mostraba el encabezado pedido. La lectura independiente confirmó la ausencia y el constructor devolvió `blocked` sin inventar un paquete. El caso `intro` de esa misma URL pidió el párrafo y el enlace observables. Una comprobación previa en PyPI mostró una página de verificación de acceso. Se dejó fuera del recuento y no se intentó sortearla.

## Fallos que se reprodujeron

- **Validación manual.** La prueba de construcción validaba los parámetros del manifiesto. La ruta manual aceptaba `"false"` como cadena y el cuerpo JavaScript podía interpretarla como verdadera. Una regresión del backend falló con ese valor antes del cambio. Ahora `script_run` valida la función de la revisión actual antes de crear la entrada del historial. El banco manual comparte el mismo control. Diez combinaciones inválidas dejaron el historial vacío y los dos casos válidos se ejecutaron en Deno. Las rutinas manuales con esquema vacío conservan la compatibilidad con argumentos libres.
- **JavaScript exportado.** Al ejecutar únicamente los cuerpos originales en Deno, sin navegador, las 20 funciones nuevas solicitaron navegar en los 100 casos con tipo incorrecto. Las entradas fueron `null`, `1`, `"false"`, `[]` y `{}` como valor del booleano. Las 20 también solicitaron navegar con una clave desconocida. Entre las 32 funciones archivadas se rechazaron los 160 valores inválidos de tipo, ausencia o rango, pero 31 aceptaron una clave extra. La sonda intercepta la primera llamada antes de cualquier navegación. Se reforzó la instrucción de validar argumentos en la propia función. El control del backend protege los manifiestos tipados aunque el modelo omita una comprobación. Los paquetes antiguos conservan su código original.
- **Marcos anidados.** Al buscar dentro de dos elementos `frame`, el navegador encontraba la fila pero omitía la ruta necesaria para seleccionar su contenido. Se comprobó el fallo con una portada y campos homónimos en varios documentos. El navegador ahora calcula la ruta con el tipo y el índice de cada marco del mismo origen en el DOM. La prueba lee la fila correcta en `iframe` y en dos `frame` anidados y distingue un selector ambiguo de uno ausente.
- **Mensajes de edición.** La primera función generada aplicaba una condición de unicidad dentro del selector. Tanto una clave repetida como una inexistente dejaban el selector sin coincidencias. En ambos casos se evitó la escritura, pero se obtuvo el mismo error de espera. La documentación de la API que recibe Ca2Web indica que se espere primero la lista y después se deje al selector exacto informar de los duplicados.

## Ronda final

### Revisión de estabilidad del 14 de diciembre de 2026

Se compararon los archivos locales de la generación y de la reimportación del 12 de diciembre. Los veinte paquetes de `regenerated` coincidían con los importados en `final`. Al emparejar por función y argumentos, las 40 parejas devolvieron datos idénticos. Esta revisión reutilizó resultados históricos. Las páginas dinámicas pueden producir resultados nuevos entre dos lecturas legítimas.

Seis de las veinte construcciones habían necesitado más de una prueba para obtener su primera coincidencia. En `lazy` se conservó la segunda prueba aunque la tercera quedó sin confirmar. El resumen histórico no identifica el código exacto de cada prueba descartada, así que se reprodujo por separado la selección de un éxito seguido de un fallo de la misma implementación. El banco debe conservar el historial y calificar esa entrega como no concluyente. La recuperación automática debe excluir el éxito contradicho.

### Resultados de la campaña original

Después de ajustar el generador se volvieron a crear las 20 funciones. Las 40 ejecuciones de lectura coincidieron. En Deno aislado las 20 funciones rechazaron las seis entradas incorrectas cada una antes de la primera solicitud al navegador. Hubo 120 rechazos de 120. Es un resultado de la muestra, no una garantía para cualquier generación futura.

Las 20 regeneraciones sumaron 43 pruebas internas. Hubo 34 coincidencias, cinco comprobaciones no concluyentes y cuatro fallos de ejecución. En 14 casos la primera prueba coincidió. Los otros seis necesitaron más de una prueba. En `delayed` fallaron dos esperas antes de lograr la coincidencia. El turno agotó el plazo de entrega y el sistema recuperó esa candidata ya probada. En `lazy` la última comprobación fue no concluyente y se seleccionó una anterior que coincidía. La mediana de tiempo por caso fue de 129 segundos, con un intervalo de 101 a 368 segundos incluyendo la ejecución posterior y hasta cuatro casos públicos simultáneos por lote.

| Paquetes reimportados | Funciones | Ejecuciones correctas | Entradas inválidas rechazadas por la validación del backend |
|---|---:|---:|---:|
| 31 de la campaña anterior | 32 | 96 de 96 | 192 de 192 |
| 20 regenerados | 20 | 60 de 60 | 120 de 120 |
| **51 en total** | **52** | **156 de 156** | **312 de 312** |

La sonda usa `script_save` y `script_get`, compara el paquete completo y llama al mismo validador que `script_run`. Solo envía a `routines::execute` los argumentos válidos, en modo de lectura. Cada función recibe tres entradas válidas y seis incorrectas. Las 312 pruebas negativas se hacen contra el validador, sin reservar 312 ejecuciones manuales. La integración con el historial de `script_run` se comprueba por separado en el backend y en el tablero.

Se alteraron copias del resultado para verificar el propio cotejo. Los nueve controles se detectaron. Incluyeron longitud errónea, campos intercambiados, falta de mayúsculas, ausencia de actividad, salto de enlace omitido, desplazamiento omitido, argumentos repetidos, comprobación pendiente y bloqueo incompatible con la entrega. Durante la preparación se ajustó la referencia de Ajax para esperar datos reales, se acotó el precio a la ficha y se excluyeron anclas del índice. No se usaron los textos producidos por los plugins para construir las referencias.

## Consulta y edición en una misma creación

La [sonda del tablero](../../scripts/probes/ca2web/board.mjs) abre un puerto efímero en `127.0.0.1`. Empieza con una lista vacía y un enlace a otra lista. Un `iframe` carga dos filas con títulos editables después de 650 ms. El servidor observa los eventos de edición de esta vista temporal. No persiste las filas ni usa una sesión personal.

En las dos construcciones Boss delegó `consultar` y `renombrar`. La consulta coincidió en una construcción. Cada edición consumió tres construcciones y quedó como no concluyente porque la comprobación automática solo pudo hacer una vista previa. Se mantuvo ese veredicto. Repetir una prueba de solo lectura no permite confirmar la escritura y aquí añadió tiempo al proceso.

En el segundo ensayo se comprobaron las dos claves en las dos funciones, sin cambios. A continuación, `script_run` ejecutó una vista previa con `confirmar: false` y una edición con `confirmar: true`. El servidor recibió un único evento con la clave y el resultado esperados. El historial registró los dos éxitos sin guardar el título nuevo. Al repetir una clave, tanto la consulta como la vista previa fallaron. Las dos ediciones confirmadas posteriores sobre una clave duplicada y otra ausente dejaron dos fallos en el historial y ningún evento adicional. La nueva función distinguió varias filas de una fila no encontrada. Los tiempos respectivos fueron 1,8 y 3,3 segundos frente a los 7,8 y 7,2 del primer ensayo. Son muestras individuales de dos implementaciones generadas.

## Reproducción

Se necesitan Node, Deno, el runtime de pruebas de Gennie Web para macOS y una sesión de Codex para generar. La creación con el modelo consume cuota. Las lecturas, la comparación y la reimportación no usan el modelo. Desde la raíz del checkout, elige una carpeta de prueba nueva.

```sh
cargo build --locked -p gennie-backend --example ca2web_public
probe=scripts/probes/ca2web
base=$(mktemp -d)
node "$probe/extended-reference.mjs" "$base/refs"
node "$probe/batch.mjs" "$base/created" --extended
node "$probe/verify.mjs" --extended "$base/refs" "$base/created"
node "$probe/invalid.mjs" "$base/created"
node "$probe/invalid.mjs" --unknown "$base/created"
node "$probe/batch.mjs" "$base/imported" --replay "$base/created" --extended
node "$probe/verify.mjs" --extended "$base/refs" "$base/created" "$base/imported"
```

El lote conserva los intentos y sigue con las demás páginas aunque falle una. Para repetir un único caso se indica otra carpeta y su identificador en lugar de `--extended`. El control de ausencia se ejecuta aparte. Si el sitio sigue sin encabezado, el lote de `domain` termina con error al no crear un paquete y el verificador acepta el bloqueo solo si coincide con la referencia independiente.

```sh
node "$probe/batch.mjs" "$base/created" domain
node "$probe/verify.mjs" --extended "$base/refs" "$base/created" "$base/created" domain
node "$probe/board.mjs" "$base/board"
```

Para los 31 paquetes anteriores, cada directorio de origen debe contener `<id>/generation.json` con su objeto `bundle`. Usar `reference.mjs` y `catalog.mjs` para las referencias, dos lotes con `--replay` terminados en `--all` y `catalog`, y `verify.mjs --archive` con las carpetas de referencias, origen y destino. Las trazas de ensayo, los paquetes y las bases temporales quedan fuera del repositorio.

## Verificación del código

Pasaron 180 pruebas ordinarias de las bibliotecas de Browser, Plugins, Ca2Web y el banco, además de dos del backend filtradas por `script_`. Se ejecutaron por separado tres pruebas optativas de Deno y Chromium que también pasaron. Las otras 38 optativas quedaron fuera de esta comprobación. Las cinco pruebas seleccionadas del worker de Chromium pasaron sin omisiones. También pasaron el formato del workspace, Clippy en los cinco paquetes afectados con `--no-deps`, los invariantes y la comprobación de sintaxis de las sondas JavaScript.

## Límites

La comprobación confirma el comportamiento observado en esta muestra. No cubre cambios futuros de las páginas, todos los idiomas, la entrada por voz, el botón del dashboard, el inicio desde Encargos ni las sesiones autenticadas. No se accedió a una cuenta personal para esta ampliación. Una edición de la vista temporal no acredita sincronización con iCloud ni persistencia en un servicio remoto.
