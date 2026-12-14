# Ca2Web Boss y Ca2Web en páginas públicas

**Campaña del 11 de diciembre de 2026 · macOS ARM64 · Gennie local**

La [ampliación del 12 de diciembre](ca2web-extended.md) vuelve a importar estos 31 paquetes y añade 20 páginas y un tablero de edición aislado.

## Qué se comprobó

El perfil que descompone la tarea se llama **Ca2Web Boss** (`ca2web_boss`). El perfil **Ca2Web** (`ca2web`) recibe una función por delegación, estudia la página, escribe JavaScript y prueba candidatas. La ruta se inició desde `script_generate_boss` en el controlador de plugins. Se usaron Codex con ChatGPT, el modelo `gpt-6.2-sol` de los dos perfiles de prueba, Chromium de Gennie Web y Deno. El botón del dashboard, la entrada por voz y la preparación desde un Encargo quedaron fuera de esta medición.

**Pasaron 30 de 30 páginas de 28 orígenes y un caso adicional con dos funciones.** La selección final contiene 31 plugins y 32 funciones. Las 66 ejecuciones de comprobación posteriores a la creación y las 96 posteriores a la reimportación coincidieron con los datos de referencia. Se rechazaron las 160 entradas inválidas antes de llamar al navegador.

Se iniciaron **51 solicitudes** contando los relanzamientos, el piloto y las variantes. Diez chocaron con la cola vacía antes de llamar al modelo. Las otras 41 produjeron paquetes, 40 con coincidencia interna y uno sin confirmar, el primer intento de Essays. Las 41 creaciones sumaron 60 pruebas internas. Hubo 48 coincidencias, seis resultados no concluyentes, cuatro fallos de ejecución y dos discrepancias. Son pruebas de candidatas intermedias y finales. Un paquete puede tener varias.

En las 30 creaciones principales, 24 coincidieron ya en la primera prueba. Seis necesitaron corregir la función o reunir más evidencia y una de ellas necesitó una segunda delegación. La mediana de generación fue de 126 segundos, entre 90 y 357 segundos redondeados. Es tiempo por paquete con hasta cuatro procesos simultáneos. La selección conserva el primer resultado válido para cada encargo final. El piloto de libros con límite 4 y el índice de curl tienen objetivos diferentes y se cuentan solo en el historial general.

| Página | Lectura y cálculo | Pruebas internas en orden | Segundos |
|---|---|---|---:|
| [Books to Scrape](https://books.toscrape.com/) | Título visible, precio y suma | coincide | 90 |
| [Scrape This Site · países](https://www.scrapethissite.com/pages/simple/) | País, población y suma | coincide | 100 |
| [Quotes](https://quotes.toscrape.com/) | Cita, autor y autores distintos | coincide | 90 |
| [W3Schools](https://www.w3schools.com/html/html_tables.asp) | Empresa, país y países distintos | coincide | 100 |
| [DataTables](https://datatables.net/examples/basic_init/zero_configuration.html) | Tabla ordenada por JavaScript y suma de salarios | coincide | 117 |
| [The Internet](https://the-internet.herokuapp.com/tables) | Apellidos y suma de deudas de la segunda tabla | coincide | 119 |
| [Scrape This Site · hockey](https://www.scrapethissite.com/pages/forms/) | Equipos y suma de victorias | coincide | 96 |
| [Web Scraper](https://webscraper.io/test-sites/e-commerce/static/computers/laptops) | Portátiles y suma de precios | coincide | 103 |
| [Quotes JS](https://quotes.toscrape.com/js/) | Citas cargadas por JavaScript y autores distintos | coincide | 94 |
| [BCE](https://www.ecb.europa.eu/stats/policy_and_exchange_rates/euro_reference_exchange_rates/html/index.en.html) | Divisas y tasas distintas | coincide | 122 |
| [Python](https://docs.python.org/3/tutorial/index.html) | Capítulos principales del tutorial | coincide → coincide | 139 |
| [Django](https://docs.djangoproject.com/en/stable/intro/) | Índice de introducción sin subsecciones | sin confirmar → coincide | 160 |
| [Flask](https://flask.palletsprojects.com/en/stable/) | Guía de usuario sin subsecciones | coincide → coincide | 159 |
| [Go](https://go.dev/doc/tutorial/) | Títulos de tutoriales | difiere → coincide | 143 |
| [Wikipedia EN](https://en.wikipedia.org/wiki/List_of_chemical_elements) | Nombres de elementos en orden atómico | sin confirmar → sin confirmar → coincide | 357 |
| [Git](https://git-scm.com/book/en/v2) | Capítulos del libro Pro Git | sin confirmar → coincide | 145 |
| [Node.js](https://nodejs.org/api/) | Módulos de la API | sin confirmar → coincide | 173 |
| [Gutenberg](https://www.gutenberg.org/browse/scores/top) | Ranking de libros del día anterior | coincide → coincide | 127 |
| [Paul Graham](https://www.paulgraham.com/articles.html) | Listado principal de ensayos | coincide | 114 |
| [Wikipedia ES](https://es.wikipedia.org/wiki/Anexo:Países_por_población) | Países por población | coincide | 228 |
| [MDN](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Status) | Códigos HTTP informativos | coincide | 151 |
| [Playwright](https://playwright.dev/docs/locators) | Métodos de localización recomendados | coincide | 128 |
| [Deno](https://docs.deno.com/runtime/) | Primera lista de la guía | coincide → coincide | 153 |
| [Sitemaps](https://www.sitemaps.org/protocol.html) | Fragmentos del protocolo | coincide | 114 |
| [PostgreSQL](https://www.postgresql.org/docs/current/sql-commands.html) | Comandos SQL | coincide | 172 |
| [WHATWG](https://html.spec.whatwg.org/multipage/) | Índice breve del estándar | coincide | 117 |
| [pandas](https://pandas.pydata.org/docs/user_guide/index.html) | Índice de la guía | coincide | 125 |
| [NumPy](https://numpy.org/doc/stable/user/) | Temas principales de la guía | coincide | 101 |
| [W3C](https://www.w3.org/TR/WCAG22/) | Índice de WCAG | coincide | 128 |
| [curl](https://curl.se/docs/manpage.html) | Destinos con prefijo `#--` de todo el manual | difiere → coincide | 179 |

### Cómo se decidió si funcionaba

1. Para cada URL el Boss recibió un objetivo en español. En diez casos debía extraer campos y sumar valores o contar valores distintos. En otros veinte debía separar un conjunto concreto de enlaces de la navegación y de las subsecciones, resolver direcciones absolutas, conservar fragmentos, eliminar duplicados antes de limitar y contar enlaces del mismo origen. Los selectores del verificador quedaron fuera del encargo.
2. Se comprobó que el plan, los nombres de las funciones, el origen, el manifiesto `lab-js-v1` y los parámetros coincidieran. Se exigió un veredicto `match` con una prueba elegida y se contrastó `script_get` con lo guardado. Un estado `saved` por sí solo permite candidatas sin comprobar.
3. Se ejecutó el código recuperado con `limit=3` y `limit=1`. Otra lectura de cada URL en un contexto de Chromium independiente suministró los valores de referencia. Se compararon posiciones, textos normalizados, direcciones y agregados, además de exigir actividad de lectura. Se renovaron las referencias antes de la comprobación final.
4. Se volvió a importar cada paquete con `script_save` en una SQLite y un perfil nuevos. Se verificó la igualdad del paquete y se ejecutó con 3, 1 y 2. Se usó el ejecutor real `routines::execute` en modo de solo lectura. Esta campaña pública no ejercita el historial de `script_run`.
5. Se ensayaron valores ausentes, texto `"2"`, decimal `1.5`, cero y 999. El proceso de Deno aislado debía devolver un error antes de solicitar cualquier operación del navegador. Las ejecuciones positivas anteriores comprueban que el mismo código funciona con entradas válidas.

La inspección adicional de los 32 cuerpos JavaScript encontró llamadas a `navigate`, `wait_for` y `read` en todos, y a `follow` en dos. Ningún texto de referencia de más de cinco caracteres apareció literalmente en el código de su función. Es una comprobación parcial de valores fijos. Las pruebas de ejecución y comparación externa son la evidencia principal.

### Dos funciones en una misma creación

En la [segunda página de Books to Scrape](https://books.toscrape.com/catalogue/page-2.html) el Boss delegó `ficha` y `comparar`. La primera sigue el enlace a la ficha del libro y devuelve título, UPC y unidades. La segunda sigue el paginador, lee ambos precios y calcula la diferencia con signo. Se comprobaron las posiciones 2, 1 y 3 con una lectura aparte de ambas páginas y las tres fichas. Se hicieron dos creaciones completas. En la primera, la comparación necesitó una segunda prueba. En la segunda, las dos funciones coincidieron en su primera prueba. Las seis salidas de cada creación y las seis de la reimportación del paquete seleccionado coincidieron.

## Fallos reproducidos y cambios

| Evidencia | Causa y corrección | Comprobación |
|---|---|---|
| 10 de 12 solicitudes del primer lote devolvieron «Ya hay una operación JavaScript en curso» en menos de un segundo. | El trabajador despertaba al arrancar y competía por el bloqueo de JavaScript con la cola vacía. Ahora consulta si hay trabajo pendiente y conserva la reserva atómica después del bloqueo. | La prueba de regresión con el bloqueo retenido falló antes y pasó después. Se relanzaron las diez solicitudes. El bloqueo sigue siendo necesario cuando hay trabajo real. |
| En siete filas con una espera por fila solo llegaban al verificador cuatro lecturas. | El máximo de ocho observaciones incluía las esperas. Ahora se cuentan los bytes del arreglo completo hasta 16 KiB, con el límite general de 100 operaciones. | La prueba local con Deno y Chromium recuperó las siete lecturas en el orden de la salida. Una respuesta que exceda el presupuesto aún puede quedar fuera. |
| Siete rechazos de lectura durante el análisis de Python, Django, Go, Git y Sitemaps. | El esquema ofrecía opciones que el análisis visual rechazaba. Ahora describe texto por selector y los rechazos locales conservan el presupuesto. La rutina generada sigue pudiendo leer enlaces. | Se repitieron las cinco creaciones con los mismos encargos. Hubo cero rechazos de ese tipo y las diez ejecuciones positivas coincidieron. Es una muestra pequeña con un modelo variable. |
| En [Essays](https://www.paulgraham.com/articles.html) fallaron tres pruebas y dos ejecuciones posteriores. | El Boss interpretó «sin navegación» como usar la pestaña ya cargada. La rutina comenzaba en blanco. Ahora se explica la apertura inicial autorizada y cómo distinguirla de la navegación del sitio. | Con el mismo encargo, la nueva delegación abrió la página y leyó el listado situado debajo de las recomendaciones. La primera prueba y la importación coincidieron. |
| El mismo intento de Essays terminó en una candidata sin probar (`not_run`) y no se volvió a delegar. | El cierre ocultaba la última lectura fallida. Ahora se conserva el motivo y el Boss admite otro intento tras lecturas fallidas, discrepantes o no concluyentes. Se propaga también si se intentó una interacción para frenar la repetición. | La prueba de regresión pasó de quedarse en el primer intento a seleccionar el segundo. La repetición pública de Essays ya resolvió la entrada en el primero. La nueva rama de reintento se verificó de forma determinista en Rust. |

El checkout ya incluía recuperación del plan y de candidatas y un límite de tres construcciones por función, con hasta tres pruebas por construcción. La campaña ejercitó esa recuperación en Wikipedia en inglés. Dos comprobaciones no concluyentes dieron paso a una nueva delegación y una coincidencia. Un impedimento explícito o una interrupción conserva su efecto. El lote independiente sigue con las demás páginas incluso si se agotan los intentos de una.

### Errores y ambigüedades de la referencia

- DataTables reordena la tabla al inicializarse. Se esperó el contenedor de la tabla activa antes de comparar la primera fila.
- En el [índice de Node.js](https://nodejs.org/api/) se habían incluido dos enlaces introductorios. Se separó la lista de módulos y se volvió a leer. En Essays se separaron las tres recomendaciones del listado.
- En el [manual de curl](https://curl.se/docs/manpage.html) el primer encargo pedía opciones de la lista. El verificador incluía las menciones anteriores al índice. Al tomar el índice por separado coincidieron los tres límites. Se creó otra función con la instrucción explícita de recorrer todo el documento y conservar solo destinos que empiezan por `#--`.

## Alcance y uso recomendado

Las páginas son públicas, sin sesión personal, escritura, compras, envíos ni formularios. El perfil de cada caso y la base del catálogo son temporales. Se usaron versiones sucesivas del código durante el diagnóstico. Se volvieron a ejecutar los paquetes seleccionados con el ejecutor corregido. La variabilidad del modelo y los cambios de contenido impiden extrapolar esta muestra a cualquier sitio. Tres filas verificadas tampoco acreditan cobertura completa de una colección ni ejercitan por fuerza todas las ramas de deduplicación.

Para pedir una función conviene fijar la URL de entrada, el nombre de la sección, qué debe excluir, el orden y los límites. Conviene encargar la ficha y la comparación como funciones distintas si leen vistas diferentes. Antes de usar el resultado, comprobar cada función con otra entrada y repetir la ejecución en una pestaña limpia. Para sitios con cuentas, la siguiente prueba útil sería un entorno de ensayo con sesión caducada y datos sintéticos.

La metodología usa señales de contenido en lugar de pausas fijas y separa las referencias por contexto, siguiendo las prácticas de [Playwright](https://playwright.dev/docs/best-practices) y su [guía de localizadores](https://playwright.dev/docs/locators). El proceso de prueba limita el acceso directo de JavaScript con los [permisos de Deno](https://docs.deno.com/runtime/fundamentals/security/). El host media las lecturas del navegador.

## Reproducción

La [sonda Rust](../../bootstrap/examples/ca2web_public.rs) y los [casos](../../scripts/probes/ca2web/cases.mjs) usan la instalación local de Gennie Web para macOS con Patchright 1.64.2, Node, Deno 2 y Codex con una sesión válida. La campaña usó Node 26.4.0, Deno 2.6.10 y Codex CLI 0.169.0. La generación consume cuota del proveedor. La comparación y la reimportación no vuelven a pedir código. Ejecutar en la raíz del checkout.

```sh
cargo build --locked -p gennie-backend --example ca2web_public
base=$(mktemp -d /private/tmp/gennie-public.XXXXXXXX)
probe=scripts/probes/ca2web
node "$probe/reference.mjs" "$base/refs"
node "$probe/catalog.mjs" "$base/refs"
node "$probe/batch.mjs" "$base/round" --all
node "$probe/batch.mjs" "$base/round" catalog
node "$probe/check.mjs" "$base/refs" --all "$base/round"
node "$probe/catalog.mjs" "$base/refs" "$base/round"
node "$probe/invalid.mjs" "$base/round"
node "$probe/batch.mjs" "$base/replay" --replay "$base/round" --all
node "$probe/batch.mjs" "$base/replay" --replay "$base/round" catalog
node "$probe/check.mjs" "$base/refs" --all --replay "$base/replay" "$base/round"
node "$probe/catalog.mjs" "$base/refs" "$base/round" "$base/replay"
```

El lote procesa hasta cuatro casos a la vez en procesos independientes. Para continuar, repetir el comando en la misma carpeta conserva los intentos anteriores y ejecuta los ausentes. Para repetir casos concretos usar una carpeta nueva y sus identificadores en lugar de `--all`, por ejemplo `node "$probe/batch.mjs" "$base/repeat" wiki paul`. El lote devuelve error al final si faltó una confirmación. El cotejo con `--all` exige las 30 páginas sin duplicados. `catalog` se comprueba por separado. Conservar localmente solo los resultados necesarios. Las carpetas de diagnóstico incluyen trazas y bases temporales que no se deben publicar.

## Comprobaciones de regresión

Se hicieron cinco controles negativos del verificador con copias temporales de los resultados. Detectó una colección incompleta, una suma modificada, el orden de las filas invertido, un paquete guardado sin confirmar y la ausencia de lectura. Al repetir un lote con un error previo, se conservaron también los dos casos correctos que lo seguían y el proceso terminó con código 1. Un lote ya confirmado terminó con código 0.

La prueba de siete filas se ejecutó explícitamente con `cargo test --locked -p gennie-browser routine_keeps_the_last_read -- --ignored --nocapture`. Requiere Chromium y Deno locales y un servidor de prueba en un puerto de loopback asignado por el sistema. Las regresiones de cola vacía, esquema de lectura, reintento tras una versión sin probar y parada tras interacción forman parte de la suite ordinaria.

Durante la verificación se actualizaron doce inicializadores de prueba del transporte Codex para incluir `trace`. Dos pruebas del backend ahora desactivan explícitamente los perfiles que necesitan apagados, puesto que la migración 0004 los habilita al iniciar. Se evitó una colisión de nombres de carpetas entre pruebas concurrentes de adjuntos. También se simplificó una condición equivalente en Encargos y se redujo el tamaño de la variante de comparación de la interfaz de terminal para pasar Clippy. No se modificaron migraciones, preferencias personales ni el servidor del dashboard.

La pasada final de `cargo test --workspace --locked --no-fail-fast` terminó con 792 pruebas correctas, cero fallos y 87 omitidas por configuración. La de siete lecturas se ejecutó además por separado y pasó. También pasaron `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, el control de invariantes, el formato y la sintaxis de las siete sondas JavaScript y `git diff --check`.
