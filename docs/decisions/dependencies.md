# Dependencias

## Navegador Patchright — 26 de octubre de 2026

`patchright` y `patchright-core` **1.64.2**, Apache-2.0, Node >=20. Versión, dependencias, engines e integridad comprobados en el [registro npm](https://registry.npmjs.org/patchright/1.64.2) y el [mantenedor](https://github.com/Kaliiiiiiiiii-Vinyzu/patchright-nodejs). Lock npm versionado en `apps/browser/runtime`; preparación con `npm ci --ignore-scripts`. Patchright modifica el controlador compatible con Playwright y afecta solo Chromium; el mantenedor advierte diferencias como la consola desactivada y que no pasan todas las pruebas de Playwright. No garantiza evitar bloqueos.

`npm audit` en la preparación informó cero vulnerabilidades conocidas para los paquetes npm; no audita Chromium, Node ni páginas visitadas y no garantiza ausencia de fallos. Chromium se descarga con el instalador del mantenedor; diseño y límites en [D-026](browser.md).

**Pendiente de distribución:** Node.js >=20 y Chromium son dependencias externas. La aplicación release no los incluye; cada usuario necesita preparar el runtime, y el enlace a Node depende de que su instalación permanezca en la misma ruta. Una distribución autónoma con Node privado y Chromium incluido o descargado de forma guiada queda pendiente; no se implementa en este cambio. Python 3 y las herramientas macOS también son necesarias para preparar el bundle de Gennie Web.

Actualización de interfaz del 24 de octubre de 2026: Flutter 3.47.8 con Dart 3.13.7; puente flutter_rust_bridge 2.13.0, licencia MIT. La biblioteca Rust y el paquete Dart usan la misma versión del puente. Rust mínimo del workspace: 1.92. Lockfiles versionados; no equivalen a certificación de seguridad.

| Dependencia UI | Versión | Propósito / fuente |
|---|---|---|
| Flutter / Dart | 3.47.8 / 3.13.7 | Escritorio; [archivo oficial](https://docs.flutter.dev/install/archive), licencias BSD |
| flutter_rust_bridge | 2.13.0 | FFI generado Rust/Dart, MIT; [registro Rust](https://crates.io/crates/flutter_rust_bridge/2.13.0), [registro Dart](https://pub.dev/packages/flutter_rust_bridge/versions/2.13.0) |
| flutter_svg | 2.3.0 | Assets SVG; [registro](https://pub.dev/packages/flutter_svg/versions/2.3.0) |
| flutter_markdown_plus | 1.0.12 | Respuestas Markdown; [registro](https://pub.dev/packages/flutter_markdown_plus/versions/1.0.12). Sustituye flutter_markdown descontinuado |
| url_launcher | 6.3.3 | Enlaces por acción del usuario; [registro](https://pub.dev/packages/url_launcher/versions/6.3.3) |
| window_manager | 0.5.2 | Ciclo de ventana; [registro](https://pub.dev/packages/window_manager/versions/0.5.2) |
| Inter | 4.1 | TTF locales 400/500/600/700, SIL OFL 1.1; [origen](https://github.com/rsms/inter/releases/tag/v4.1) |

Conservar licencias en assets y paquete. La revisión del backend siguiente conserva contexto de su fecha original; revisar el lockfile actual antes de concluir sobre dependencias transitivas o avisos. La migración elimina dependencias del renderer anterior y sus adaptadores; la ventana pertenece al runner Flutter.

| Dependencia backend | Exacta | Features/motivo | Fuentes |
|---|---|---|---|
| rusqlite | 0.40.2 | defaults off; bundled evita SQLite distinto por OS; sin extensiones/crypto | [registro](https://crates.io/crates/rusqlite/0.40.2), [mantenedor](https://github.com/rusqlite/rusqlite) |
| dotenvy | 0.15.7 | parser .env sin mutar entorno; MSRV 1.56.1 | [registro](https://crates.io/crates/dotenvy/0.15.7), [mantenedor](https://github.com/allan2/dotenvy) |
| sha2 | 0.11.0 | defaults off; checksum de migraciones; MSRV 1.85 | [registro](https://crates.io/crates/sha2/0.11.0), [mantenedor](https://github.com/RustCrypto/hashes) |


## Avisos y límites
Revisión histórica del 11 de octubre; no describe el lockfile posterior a Flutter. Consultada [RustSec advisory-db](https://github.com/RustSec/advisory-db) actual: rusqlite RUSTSEC-2020-0014 y 2021-0128 están corregidos en la versión elegida; sha2 RUSTSEC-2021-0100 afecta 0.9.7, no 0.11.0. No directorio encontrado para dotenvy en ese snapshot; esto no prueba ausencia de vulnerabilidad ni compromiso.

## Dictado local — 2026-10-11
Versiones exactas comprobadas con APIs oficiales crates.io y fuentes de mantenedores descargadas antes de incorporar:

| Dependencia | Versión | Motivo/MSRV/licencia | Fuente |
|---|---|---|---|
| transcribe-cpp | 0.3.1 | Motor usado por Handy 0.9.8; Metal, defaults off; Rust 1.74, MIT. sys 0.3.1 contiene C++/ggml | [registro](https://crates.io/crates/transcribe-cpp/0.3.1), [mantenedor](https://github.com/handy-computer/transcribe.cpp) |
| cpal | 0.16.0 | CoreAudio, defaults off; Rust 1.70, Apache-2.0 | [registro](https://crates.io/crates/cpal/0.16.0), [mantenedor](https://github.com/RustAudio/cpal) |
| handy-keys | 0.3.4 | Atajo global pressed/released y bloqueo; MIT, registro no declara MSRV; compilado con workspace 1.95 | [registro](https://crates.io/crates/handy-keys/0.3.4), [mantenedor](https://github.com/handy-computer/handy-keys) |
| reqwest | 0.12.28 | Descarga HTTPS aislada, blocking/rustls-tls, defaults off; Rust 1.64, MIT OR Apache-2.0 | [registro](https://crates.io/crates/reqwest/0.12.28) |
| serde / serde_json | 1.0.229 / 1.0.154 | IPC de estados y texto efímero, derive; Rust 1.56 / 1.71, MIT OR Apache-2.0 | [serde](https://crates.io/crates/serde/1.0.229), [serde_json](https://crates.io/crates/serde_json/1.0.154) |

No Tauri, ONNX, CUDA ni servidores en Gennie. Comprobados manifests/features del artefacto macOS; transcribe-cpp 0.3.1 coincide con la integración Handy inspeccionada, sin asumir que la versión más reciente 0.4.0 preserve su API. CMake y compilador C++ son necesarios para construir el motor. Modelo Q8_0 con licencia OpenMDW-1.1: [ficha oficial NVIDIA](https://huggingface.co/nvidia/nemotron-3.5-asr-streaming-0.6b) y [conversión Handy](https://huggingface.co/handy-computer/nemotron-3.5-asr-streaming-0.6b-gguf/tree/8139c4ec14bdc45c361adf8d57c27c28e7478272). SHA-256 LFS b94545b313b3223fda7b2857a52681da813935c2127643d1e9ff0c23d988089c; 751094240 bytes. No costo por minuto local; no prueba de ser mejor modelo en todas las condiciones.

RustSec revisado en snapshot 7eebec69c352c7191b1f13eb95dd510eeca5d1de: sin directorios para nuevas dependencias directas CPAL/handy-keys/transcribe-cpp/reqwest. Avisos de red del lock comparados por rangos: rustls 0.23.45 corrige RUSTSEC-2026-0285; webpki 0.103.15 cubre hasta RUSTSEC-2026-0104; bytes 1.12.1 corrige 2026-0007; quinn-proto 0.11.19 cubre 2026-0185; tokio 1.53.2, hyper 1.12.0 y demás versiones revisadas están en rangos corregidos. Ring 0.17.14 tiene aviso informativo unmaintained 2025-0007: se conserva como proveedor TLS transitivo de reqwest y exige reevaluación, junto con los límites históricos de esa revisión. No equivale a cargo audit, auditoría de C++/ggml o garantía de ausencia de vulnerabilidades.

## Runtime externo Laya — 2026-10-12
Sin dependencias Rust nuevas de registro: gennie-decisions reutiliza core/db/serde/serde_json y se añade al lock como crate de workspace. Se reutiliza el entorno instalado de PromptInspector, sin modificar sus paquetes: Python 3.12.13, laya 0.3.5, torch 2.14.0, transformers 5.17.0, safetensors 0.8.0. [Registro exacto Laya](https://pypi.org/project/laya/0.3.5/) y [modelo del mantenedor](https://huggingface.co/convaiinnovations/laya). Revisión multilingual 7b928d828b7b0e022f929d9bd2e44165aa270148 comprobada en el checkpoint local de la comparación; configuración max_len=1024, head_max_len=256. La inferencia está forzada offline y las rutas son explícitas. No se incorporó una instalación transitiva nueva ni una auditoría completa de Python/PyTorch; la reutilización no certifica ausencia de vulnerabilidades. No usar afirmaciones de calibración del mantenedor como garantía del ejecutor: las pruebas locales mostraron selecciones incorrectas.

## Voz Kokoro MLX — 2026-10-13
`gennie-tts` reutiliza core/db/serde/serde_json sin nuevos crates externos. Entorno aislado en datos de Gennie: Python 3.12.13, `kokoro-mlx` 0.1.2 y `sounddevice` 0.5.6, instalados y probados en Apple Silicon. El [mantenedor](https://github.com/gabrimatic/kokoro-mlx) declara macOS 13+, Python 3.10–3.12, MLX 0.31+, inferencia local, voz española y licencia MIT para el código; los pesos Kokoro se descargan aparte con licencia Apache 2.0. La instalación transitiva de Python no equivale a auditoría de sus 93 paquetes ni fija el hash de los pesos. El modelo descargado en este Mac produjo WAV y audio por altavoces; no demuestra todos los dispositivos de salida ni una instancia UI nueva.

Para preparar las respuestas con citas, `gennie-presence` usa `pulldown-cmark` =0.13.4 ya presente en Cargo.lock, ahora como dependencia directa con `default-features = false`; no se incorporan sus features HTML/CLI. El manifiesto publicado indica licencia MIT y Rust 1.71.1 mínimo. Su [API oficial](https://docs.rs/pulldown-cmark/0.13.4/pulldown_cmark/) expone eventos de Markdown para separar texto y enlaces sin renderizar HTML.

## Reminders plugin — 2026-10-14

`gennie-reminders-plugin` es un crate local: reutiliza `gennie-core`, `gennie-config` en pruebas y las versiones ya fijadas de `serde`/`serde_json`. No incorpora versiones nuevas de registro ni paquetes Swift externos. El puente compila con Foundation y EventKit del SDK de macOS instalado; requiere `swiftc` durante el build. Esta incorporación no equivale a una auditoría nueva de las dependencias preexistentes.

## Compilación con Xcode 27 — 24 de octubre de 2026

Con Xcode 27.1, Rust 1.95 y destino macOS 12, la biblioteca de `zerofrom-derive` generada en release no cargó: `mis-aligned LINKEDIT string pool`. La firma era válida; `ctypes.CDLL` reprodujo el rechazo y `cargo build --release --target aarch64-apple-darwin --locked -p zerofrom` falló con E0463. El mismo comando con `CARGO_PROFILE_RELEASE_BUILD_OVERRIDE_STRIP=none` pasó. Se fija `profile.release.build-override.strip=false` en el workspace para conservar símbolos en proc-macros/build scripts, sin cambiar versiones ni optimización del producto. Coincide con los defectos documentados de [Rust](https://github.com/rust-lang/rust/issues/157750) y [LLVM](https://github.com/llvm/llvm-project/issues/203678); reevaluar el ajuste cuando cambie el toolchain.

## Imagen de perfil — 28 de octubre de 2026

`image` =0.25.10, mantenido por image-rs, MIT OR Apache-2.0, MSRV 1.88 (workspace 1.92); registro oficial sin marca yanked. Se habilitan solo PNG/JPEG/WebP con defaults apagados: sin AVIF, TIFF, EXR, Rayon ni decodificadores C añadidos. Fuentes: [registro exacto](https://crates.io/crates/image/0.25.10), [API y límites](https://docs.rs/image/0.25.10/image/struct.Limits.html), [mantenedor](https://github.com/image-rs/image). Dimensiones tienen límite estricto; max_alloc es una protección de mejor esfuerzo, no un sandbox. Cargo.lock fija tránsito, incluidos png 0.18.1, image-webp 0.2.4, zune-jpeg 0.5.15, moxcms 0.8.1 y zlib-rs 0.6.8. Los mínimos declarados por las dependencias nuevas son compatibles con 1.92; miniz_oxide, quick-error y simd-adler32 no declaran MSRV. Los avisos de sus autores se conservan en third_party/avatar-licenses.txt, copiados de las fuentes de esas versiones; build.sh los incluye en Resources/ThirdParty antes de firmar.

`file_selector` =1.1.0, publicado por flutter.dev, BSD-3-Clause, Dart 3.9 / Flutter 3.35 mínimos. Usa selector del sistema bajo demanda; macOS 10.14+, Linux/Windows y otros destinos declarados por el mantenedor. Fuentes: [registro/versiones](https://pub.dev/packages/file_selector/versions/1.1.0), [código/mantenimiento](https://github.com/flutter/packages/tree/main/packages/file_selector), [política de seguridad](https://github.com/flutter/packages/security). El lock resuelve macOS 0.9.5+2 y otros adaptadores; el conjunto requiere Flutter 3.47, compatible con el SDK 3.47.8 de este checkout. El runner incluye user-selected.read-only; no añade sandbox ni permisos de escritura. Las plataformas distintas de macOS conservan su verificación pendiente.

Revisión de RustSec en snapshot `40f5be6fb12ed93fc591bf4ab23b7d793b3f2239`: se inspeccionaron image y 16 dependencias de imagen/compresión. [RUSTSEC-2019-0014](https://rustsec.org/advisories/RUSTSEC-2019-0014.html) y [2020-0073](https://rustsec.org/advisories/RUSTSEC-2020-0073.html) quedan en rangos corregidos para image 0.25.10; [2024-0401](https://rustsec.org/advisories/RUSTSEC-2024-0401.html) en rango corregido para zlib-rs 0.6.8. No había entradas para los otros nombres inspeccionados en ese snapshot. La política Flutter remite a su canal de reporte; esa revisión y el resultado del resolver no equivalen a auditar todo el workspace ni certificar ausencia de vulnerabilidades.


## Validación de entradas MCP — 29 de octubre de 2026

jsonschema =0.60.2, MIT, MSRV declarado 1.85.0, registro oficial sin yanked; se habilita con default-features=false, sin resolución HTTP/archivo ni TLS/IDNA de sus defaults. Se usa options().offline() y límites de backtracking/tamaño de patrones; referencias externas fallan en lugar de provocar IO. No es un sandbox ni un límite de CPU absoluto. Fuentes: [registro exacto](https://crates.io/crates/jsonschema/0.60.2), [mantenedor](https://github.com/Stranger6667/jsonschema), código del paquete publicado 0.60.2 y [política/avisos del mantenedor](https://github.com/Stranger6667/jsonschema/security). No se detectó SECURITY.md en la consulta; esto no prueba ausencia de defectos.

Cargo.lock fija el tránsito, incluidos referencing/jsonschema-regex/jsonschema-value 0.60.2, fancy-regex 0.19.2 y num/fraction. Se revisó la clausura efectiva de 65 paquetes para macOS; los MSRV declarados no exceden 1.85, varios paquetes no declaran mínimo. La compilación con el toolchain instalado no demuestra todas las plataformas o Rust mínimos sin declarar. Los avisos se conservan en third_party/mcp-licenses.txt y build.sh los copia a Resources/ThirdParty antes de firmar. jsonschema-regex/value usan la licencia MIT del mismo commit publicado que jsonschema (0b657fa991c9333908e8c51e8a582d602aac5391); uuid-simd/vsimd 0.8.0 usan la licencia del commit d74c030d9dc4f3cae02146d1f497ff62726ef09a del mantenedor. Sus paquetes no traían ese texto.

RustSec snapshot 40f5be6fb12ed93fc591bf4ab23b7d793b3f2239 consultado para esa clausura: sin entradas para jsonschema/referencing/fancy-regex; avisos de hashbrown, lock_api, once_cell, regex, smallvec y zerocopy en rangos corregidos/no afectados para las versiones fijadas (hashbrown 0.14.5/0.17.1, lock_api 0.4.14, once_cell 1.21.4, regex 1.13.1, smallvec 1.16.3 y zerocopy 0.8.63). No equivale a cargo audit del workspace ni garantiza ausencia de vulnerabilidades.


## Calendario IANA de Encargos — 29 de octubre de 2026

jiff =0.2.38 (BurntSushi/jiff), Unlicense OR MIT, MSRV declarado 1.70, registro sin yanked en la consulta. Defaults apagados, solo std/tzdb-zoneinfo: usa archivos de zona del sistema, sin base IANA incrustada ni red. macOS es el destino comprobado; no afirmar compatibilidad efectiva con Windows ni disponibilidad de zoneinfo en otra instalación. Fuente: [registro exacto](https://crates.io/crates/jiff/0.2.38), [mantenedor y cambios](https://github.com/BurntSushi/jiff/blob/master/CHANGELOG.md) y código publicado de esa versión.

Cargo.lock fija jiff-core 0.1.1 (también MIT OR Unlicense, MSRV 1.70). cargo tree normal para macOS muestra solamente jiff → jiff-core; el lock incluye opciones como jiff-static/portable-atomic-util/defmt que no se activan en este destino. Avisos MIT exactos de ambos paquetes copiados desde las fuentes publicadas en third_party/time-licenses.txt; build.sh los incorpora a Resources/ThirdParty antes de firmar. El workspace requiere Rust 1.92.

La consulta a crates/jiff y crates/jiff-core en RustSec no encontró esos directorios en la instantánea consultada; no equivale a auditoría completa ni demuestra ausencia de vulnerabilidades. El changelog del mantenedor documenta la corrección de impresión de bajo nivel en 0.2.30; 0.2.38 es posterior. El cálculo de horas ambiguas/inexistentes usa políticas explícitas y pruebas de calendario, no suposición de offset fijo.

## IO cancelable — 29 de octubre de 2026

libc =0.2.190 se centraliza y declara directamente en kernel/mcp para poll/fcntl sobre descriptores propios. Ya estaba resuelto transitivamente en Cargo.lock con el mismo checksum; no se cambia su versión ni añade otra clausura de paquetes. El manifiesto publicado declara Rust 1.65 (workspace 1.92), MIT OR Apache-2.0 y std por defecto; no se añade otro feature. Compilado/probado en macOS arm64; otros destinos no se acreditan. Sus avisos ya están incluidos en third_party/mcp-licenses.txt. Fuentes: [API exacta](https://docs.rs/libc/0.2.190/libc/), [mantenedor](https://github.com/rust-lang/libc) y el índice oficial Cargo local (yanked=false en el registro almacenado). La API web de crates.io no estuvo accesible; no se presenta la caché como consulta actual del servidor.

El snapshot RustSec 40f5be6fb12ed93fc591bf4ab23b7d793b3f2239 disponible de esta revisión no contiene entradas de crates/libc. Esto no audita todo el workspace ni garantiza ausencia de defectos o avisos posteriores. Metadatos/MSRV/licencia/checksum y alcance guardados en .verification/assistant-chat-real/cancel-dependency.json. El código mantiene estructuras inicializadas, FD propios/RAII y escritor exclusivo durante el cambio/restauración de O_NONBLOCK; no es un sandbox. Ver [D-045](transport-cancellation.md).

D-046 reutiliza jsonschema =0.60.2/default-features=false solo como dev-dependency de Assignments para validar offline el contrato publicado. Manifiesto local exacto comprobado: MIT/MSRV 1.85.0, compatible con 1.92. La revisión de versión/avisos anterior de este mismo día sigue con su alcance; no se afirma una auditoría nueva. Comparación con Cargo.lock archivado del piloto: mismos paquetes, versiones y checksums; solo la arista dev adicional. No cambia la dependencia runtime de Assignments ni incorpora licencias nuevas al bundle. Evidencia proposal-contract-dependency.json.

`apps/tts` utiliza `websockets` 17.4 para Inworld, instalado explícitamente con `scripts/setup_inworld_tts.sh` en el entorno de voz; no se instala al iniciar Gennie. El [paquete PyPI](https://pypi.org/project/websockets/17.4/) publica procedencia y requiere Python 3.11 o superior. El [historial del mantenedor](https://github.com/python-websockets/websockets/blob/main/docs/project/changelog.rst) indica que 17.4 corrige un problema de seguridad; consulta a OSV el 9 de noviembre de 2026 sin resultados para esa versión. Esta revisión no garantiza ausencia de vulnerabilidades ni sustituye la verificación futura del artefacto.

## Audio GPT Live — 17 de noviembre de 2026

Entorno Python independiente, lock completo en `apps/live/python/live-requirements.txt`, instalación explícita mediante `scripts/setup_live.sh` usando únicamente wheels. aiortc 1.16.0 (BSD-3-Clause), sounddevice 0.5.6 (MIT), PyAV 19.0.2 (BSD-3-Clause con FFmpeg incluido) y NumPy 2.5.5 (BSD-3-Clause). Fuentes: [aiortc](https://pypi.org/project/aiortc/1.16.0/), [sounddevice](https://pypi.org/project/sounddevice/0.5.6/), [PyAV](https://pypi.org/project/av/19.0.2/), [NumPy](https://pypi.org/project/numpy/2.5.5/). Python 3.12 o posterior y macOS 14 ARM64 para las wheels verificadas; no modifica la plataforma mínima del flujo anterior. Cada paquete conserva sus licencias en el entorno instalado. No se empaqueta Python en el bundle.

Se consultaron los avisos de versiones exactas en la API JSON de PyPI para las 15 dependencias fijadas: no informó avisos para esas versiones. Esta consulta no sustituye una auditoría de FFmpeg/PortAudio ni garantiza ausencia de vulnerabilidades. La implementación depende de una interfaz experimental de Codex y usa auriculares al no incorporar AEC. [Diseño, verificación y límites](../verification/gpt-live.md).

## Terminal Rust

El ejecutable de Gennie usa [Ratatui 0.30.2](https://crates.io/crates/ratatui/0.30.2) (MIT, Rust 1.88) con Crossterm 0.29 y cálculo de líneas renderizadas. [Crossterm 0.29.0](https://crates.io/crates/crossterm/0.29.0) (MIT, Rust 1.63) aporta teclado, pegado y restauración del terminal en Unix y Windows. La portabilidad de la capa de terminal es independiente de los módulos de Gennie. [unicode-width 0.2.2](https://crates.io/crates/unicode-width/0.2.2) y [unicode-segmentation 1.13.3](https://crates.io/crates/unicode-segmentation/1.13.3) calculan la posición del cursor y la eliminación por grafema. Ambas tienen licencia MIT o Apache-2.0.

Se retiran las dependencias de interfaz anteriores y su puente. Consulta de avisos por nombres de paquetes nuevos el 6 de diciembre de 2026. No se realizó una auditoría transitiva del lockfile.

## Presentación de Telegram — 8 de diciembre de 2026

`gennie-telegram` reutiliza `pulldown-cmark` =0.13.4, ya fijado en el workspace/lock, con `default-features = false`. Solo habilita en el parser tablas, tachado y listas de tareas; no usa el renderizador HTML ni `ENABLE_WIKILINKS`. El manifiesto instalado declara MIT y MSRV 1.71.1, compatible con el workspace. Fuentes revisadas: [API/mantenedor](https://docs.rs/pulldown-cmark/0.13.4/pulldown_cmark/) y [RustSec](https://rustsec.org/packages/pulldown-cmark.html). RustSec enumera 2026-0414 y 2026-0433 sobre wikilinks, opción no habilitada en esta ruta. No es una auditoría completa ni una garantía de ausencia de vulnerabilidades; no se añaden versiones ni paquetes de registro.

## Decodificación local de adjuntos — 8 de diciembre de 2026

No se añaden crates ni versiones. Transcripción reutiliza transcribe-cpp =0.3.1 y el GGUF ya verificado; FFmpeg se usa como ejecutable local para OGG/Opus y demás audio aceptado, con argumentos explícitos y sin shell. Este equipo tiene FFmpeg 9.0.2 en PATH; la app no lo instala ni descarga. Se limita al protocolo `fd` sobre el descriptor heredado del archivo elegido y a demuxers de audio concretos, con salida PCM/tamaño/tiempo acotados. Fuentes: [protocolos del mantenedor](https://ffmpeg.org/ffmpeg-protocols.html) y [API Rust existente](https://docs.rs/transcribe-cpp/0.3.1/transcribe_cpp/). Es una dependencia externa de ejecución, no una auditoría de FFmpeg o de sus codecs; su ausencia se informa sin recurrir a ASR remoto.

## Adjuntos de Telegram — 8 de diciembre de 2026

Telegram reutiliza versiones ya presentes en el lock: image =0.25.10 (PNG/JPEG/WebP), sha2 =0.11.0 y jsonschema =0.60.2, además de MCP local. Se centraliza base64 =0.22.1, ya transitivo, sin incorporar una versión nueva. Manifiestos descargados: MSRV 1.88/1.85/1.85/1.48 respectivamente, compatibles con Rust 1.95; image/sha2/base64 MIT o Apache-2.0 y jsonschema MIT. No se habilitan codecs extra, servidor entrante ni dependencias nuevas de registro. Multipart se construye con campos fijos, límites, nombre saneado y separador que no aparece en archivo/caption/nombre, conservando el cliente HTTPS existente.

Fuentes: [image](https://docs.rs/image/0.25.10/image/), [sha2](https://docs.rs/sha2/0.11.0/sha2/), [jsonschema](https://docs.rs/jsonschema/0.60.2/jsonschema/), [base64](https://docs.rs/base64/0.22.1/base64/). Se consultaron los registros [RustSec image](https://rustsec.org/packages/image.html), [sha2](https://rustsec.org/packages/sha2.html) y [base64](https://rustsec.org/packages/base64.html), que muestran avisos históricos; la página de paquete jsonschema no respondió en esta consulta. No equivale a una auditoría transitiva ni certifica ausencia de vulnerabilidades. El esquema local del Codex instalado confirma UserInput.image con URL/data URL; la modalidad se comprobó además con el proveedor real.

## Firma de apertura de la Mini App — 8 de diciembre de 2026

Telegram pasa a depender explícitamente de `ring` 0.17.14 para volver a verificar Ed25519 en el Mac. Ya era una dependencia transitiva de rustls y el lockfile conserva la versión. El crate declara MSRV 1.66 y licencia Apache-2.0 AND ISC. Los avisos de RustSec consultados afectan versiones anteriores a esta. [Metadatos de ring](https://docs.rs/crate/ring/0.17.14/source/Cargo.toml.orig) · [RustSec](https://rustsec.org/packages/ring.html).

## Dashboard de escritorio (2026-12-08)

- El dashboard web reemplaza Tao y Wry por [Axum 0.8.9](https://docs.rs/crate/axum/0.8.9) y [Tokio 1.53.2](https://crates.io/crates/tokio/1.53.2), mantenidos en tokio-rs y licenciados bajo MIT. Axum aporta HTTP/1 y JSON. Tokio ya estaba en el lockfile; se habilitan el runtime, red, señales, colas y plazos. Axum declara Rust 1.80 y el workspace conserva Rust 1.92. Los recursos React siguen embebidos.
- Para logos, dashboard reutiliza Reqwest 0.12.28, Image 0.25.10 con decodificación ICO y Regex 1.13.1, ya presentes en el lockfile. En macOS reutiliza los bindings [objc2 AppKit](https://docs.rs/objc2-app-kit/0.3.2) y [Foundation](https://docs.rs/objc2-foundation/0.3.2) para consultar los iconos de apps instaladas. La operación queda en dashboard y no añade una ventana.


- El frontend usa las fuentes Geist de Fontsource, componentes del [registro ShadCN para Vite](https://ui.shadcn.com/docs/installation/vite), React, Tailwind, Lucide y el renderizador Markdown. Los manifiestos y lockfiles fijan las versiones. Vite y Node se usan durante la compilación. El binario distribuye sus recursos estáticos.

## Autenticación local del dashboard

`bcrypt` **0.19.3**, MIT, usa hash y verificación sin truncar con coste 12, como Metra. La edición 2024 y los requisitos publicados de las nuevas dependencias transitivas son compatibles con Rust 1.92. El lockfile fija también `blowfish` 0.10.0, `cipher` 0.5.2, `inout` 0.2.6 y `byteorder` 1.5.1. Gennie conserva `ring` para generar y resumir tokens de sesión. Fuentes consultadas el 9 de diciembre de 2026. [Registro](https://crates.io/crates/bcrypt/0.19.3) · [Mantenedor](https://github.com/Keats/rust-bcrypt/releases/tag/v0.19.3) · [Avisos RustSec](https://rustsec.org/packages/bcrypt.html).

## Consola del banco de plugins — 10 de diciembre de 2026

- Ratatui 0.30.2, MIT y Rust 1.88. Backend Crossterm 0.29 y cálculo de líneas renderizadas para acotar el desplazamiento del prompt. [Registro](https://crates.io/crates/ratatui/0.30.2) · [mantenedor](https://github.com/ratatui/ratatui).
- Crossterm 0.29.0, MIT y Rust 1.63. Eventos de teclado y pegado en bloque con la selección de features del banco. [Registro](https://crates.io/crates/crossterm/0.29.0) · [mantenedor](https://github.com/crossterm-rs/crossterm).

La búsqueda en [RustSec](https://rustsec.org/advisories/) no mostró avisos específicos para estas dos dependencias directas. La revisión no cubre todas las transitivas ni las consolas de otras plataformas.
