# GPT Live en Gennie

En la TUI, Chats → Opciones ofrece Iniciar GPT Live y Finalizar GPT Live. El inicio requiere confirmar el envío de audio. El borrador escrito queda disponible al finalizar. La selección es transitoria y conserva los ajustes de Nemotron, Kokoro e Inworld.

## Preparación y uso

Ejecutar `./scripts/setup_live.sh` una vez. Prepara un entorno separado en `~/Library/Application Support/soc/live/.venv`, con versiones fijadas en `apps/llm/python/live-requirements.txt`; no abre dispositivos ni inicia Codex. La preparación se ejecutó correctamente en este Mac con Python 3.13 y macOS ARM64. Estas wheels requieren macOS 14 o posterior; no se acredita compatibilidad Live con versiones anteriores.

Compilar el checkout actualizado con el lanzador habitual. En Chats abrir Opciones y elegir Iniciar GPT Live. Se informa antes de iniciar que el audio se envía a OpenAI y que puede consumir cuota o generar cargos. Usar auriculares: este transporte Python no implementa cancelación acústica de eco. La entrada utiliza el micrófono guardado en Dictado, también cuando ese módulo está apagado. Si Dictado tiene seleccionada la entrada del sistema, Live usa esa entrada. La salida utiliza el dispositivo predeterminado del sistema.

Finalizar voz cierra audio, sesión Live y proceso Codex de esa conexión. Un envío posterior reanuda el hilo persistido. Salir de la TUI cancela los procesos propios antes de cerrar SQLite. No termina procesos de otras instancias.

## Integración

`codex::live` ejecuta el proceso de audio bajo demanda y negocia mediante el app-server que ya posee el worker conversacional. No extrae tokens, no usa API key y no crea HTTP entrante. La señalización SDP se transmite únicamente por pipes en memoria. El proceso Python no recibe las variables OPENAI_API_KEY, CODEX_API_KEY o ACCESS_TOKEN. Audio, SDP y errores libres del proveedor no se escriben en diario o logs. Las transcripciones sí se guardan como mensajes del historial existente.

La solicitud usa `thread/realtime/start`, v3, `gpt-live-1-codex`, WebRTC y el hilo activo con el mismo perfil, herramientas MCP y permisos que Codex. No habilita herramientas adicionales. Mientras Live ocupa el worker se bloquean envíos y cambios conversacionales; el coordinador suspende el tick de dictado y vacía la narración TTS. Al terminar se reactiva el flujo habitual.

Las transcripciones completas se filtran por hilo y solo admiten roles user/assistant y texto acotado. Se admite tanto `thread/realtime/item/completed` (canónico, deduplicado por ID) como `thread/realtime/transcript/done` (legacy, sin ID). Se elige la primera superficie que entrega texto final durante cada sesión y se consume solo esa superficie para no duplicar segmentaciones incompatibles. Dos frases iguales de la misma superficie se conservan como intervenciones distintas. Si el proveedor mezcla superficies con cobertura diferente, puede faltar texto: no existe una identidad común para reconciliarlas con seguridad. No se convierten deltas provisionales en mensajes completos. Los turnos delegados intentan registrar inicio/final y evidencia MCP mediante el diario existente. Ese diario exige una solicitud de usuario nueva para vincular cada turno: si las transcripciones canónicas llegan tarde o Codex delega varios turnos sobre la misma frase, el vínculo puede rechazarse y Live se cierra con error visible. No se crea una solicitud inventada ni se presenta ese caso como acción confirmada. Esta limitación requiere validación real del orden de eventos del proveedor antes de considerar completo el uso de herramientas por voz. Al cerrar se mata la conexión propia para impedir que una delegación tardía continúe; las herramientas que estaban ejecutándose pueden tener resultado incierto según los límites de cancelación existentes.

El contexto inicial es el que Codex aporta desde ese hilo. Esta implementación no añade una segunda carga del historial local ni inyecta automáticamente los avisos externos que el flujo escrito prepara al enviar una petición. La cobertura exacta del contexto, las transcripciones y las delegaciones depende del protocolo experimental.

## Interrupciones y límites

Finalizar voz corta captura y reproducción y termina la sesión. El buffer de reproducción está acotado a 300 ms y se vacía ante `input_audio_buffer.speech_started` / `output_audio_buffer.cleared` cuando el canal de eventos los entrega. No se ha demostrado que Live v3 emita esos eventos en todos los casos: la interrupción natural permanece pendiente de una conversación real. No existe fallback hacia una API de pago o hacia el modo anterior ante un fallo.

La prueba técnica previa de esta conversación con Codex CLI 0.169.0 y sesión ChatGPT recibió started, SDP y estado connected. No probó conversación ni facturación. WebSocket requirió API key, mientras WebRTC permitió negociar con la cuenta. No se ha confirmado el consumo exacto ni la tarifa de Live para esta cuenta; la autenticación por suscripción no demuestra gratuidad.

## Evidencia histórica del escritorio

- Rust: tres pruebas del receptor con procesos reales simulados: filtrado/deduplicación de historial, error redactado, stop temprano y limpieza de procesos.
- Python: cuatro pruebas de comandos/buffer y una negociación WebRTC local real con dispositivos simulados y audio sintético. Sin micrófono ni OpenAI.
- Flutter: selección explícita, aviso de envío, inicio/finalización y fallo recuperable; junto con regresión de cancelación del chat, 18 pruebas satisfactorias.
- `cargo check -p gennie --locked` y análisis Flutter satisfactorios durante el desarrollo; formato, Clippy de todo el workspace/all-targets y comprobación de invariantes satisfactorios. PyPI no informó avisos para las 15 versiones fijadas en la consulta realizada.

El lanzador `scripts/build.sh` completó el paquete release y su verificación de firma local ad hoc en `frontend/build/macos/Build/Products/Release/Gennie.app`. No se instaló ni se abrió.

No se acredita una conversación real con micrófono/altavoces, ejecución real de herramientas por voz, consumo de cuota o recorrido de ventana nativa. La implementación no está desplegada ni se reinició una instancia personal.

Fuentes:
- [App-server de Codex 0.169.0](https://github.com/openai/codex/blob/rust-v0.169.0/codex-rs/app-server/README.md)
- [Uso de Codex con ChatGPT](https://help.openai.com/en/articles/11369540-using-codex-with-your-chatgpt-plan)

## Seguimiento de pruebas solicitado — 17 de noviembre de 2026

Se repitieron las pruebas enfocadas: 18 Flutter, cinco Python (incluido WebRTC local), y cuatro Rust tras añadir la regresión legacy. Clippy del crate LLM/all-targets pasó con warnings denegados.

La sonda optativa `scripts/probes/gpt_live_audio.py`, ejecutada con el Python del entorno Live, usa el worker Python de producto y Codex 0.169.0 con la sesión ChatGPT, un hogar temporal, herramientas deshabilitadas e hilo efímero. Envía silencio sintético por la entrada y pide una frase mediante appendText; no prueba reconocimiento de una frase hablada. Sustituye los dispositivos físicos y comprueba el audio decodificado y entregado al callback de reproducción simulado. No guarda audio ni contenido de transcripciones; imprime solo métricas y cierra peers, pipes, procesos y hogar temporal. Puede consumir cuota de la cuenta.

Se ejecutaron tres sesiones acotadas:

1. Primer ensayo: connected=true, 4 200 960 bytes decodificados, cero transcripciones canónicas, un transcript/done, cero herramientas, sin error del proveedor, closed=true. El criterio de historial falló. Reveló que el producto descartaba el evento legacy y por tanto perdía esa respuesta del historial.
2. Se conservó una regresión roja del receptor Rust y se añadió compatibilidad con la superficie legacy. Regresión y otras tres pruebas del receptor pasaron. Segundo ensayo: connected=true, 445 440 bytes, un transcript/done, cero herramientas, sin error del proveedor, closed=true.
3. Ensayo reforzado para distinguir audio de silencio: connected=true, 414 720 bytes decodificados y **52 930 muestras por encima de 128/32768** entregadas al callback de salida simulado; un transcript/done, cero herramientas, sin error del proveedor y closed=true.

Esto comprueba generación y transporte de audio con esta cuenta y el worker Python, además de la corrección de persistencia mediante el receptor Rust simulado. No prueba de extremo a extremo la ventana/FRB/worker Rust contra OpenAI ni dispositivos físicos, reconocimiento de voz, interrupción natural, herramientas reales o facturación exacta. Los tres ensayos no se presentan como conversación humana verificada.

Tras la corrección se reconstruyó el release mediante `scripts/build.sh`: build y verificación de firma local satisfactorios. No se abrió ni instaló el paquete. Se confirmó que no quedaron hogares temporales de la sonda. Sin commit, push o despliegue.

## Indicador de carga durante una sesión conectada

El 17 de noviembre de 2026 se reprodujo la captura del usuario montando el compositor con busy=true y GPT Live conectado. La regresión falló al encontrar un CircularProgressIndicator indeterminado en el botón de envío. El worker permanece ocupado durante la sesión de voz y ese estado activaba el indicador del compositor escrito.

Se corrigió la condición del indicador para el modo Live. La regresión exige que desaparezca y que pumpAndSettle termine durante una sesión conectada. Pasaron las 18 pruebas enfocadas de Live y cancelación y el análisis Flutter. Esta comprobación acredita el indicador visual. La recepción de voz del micrófono físico sigue requiriendo su propia comprobación.

El paquete macOS se reconstruyó con esta corrección y pasó la verificación de firma local. El recorrido de audio físico permanece pendiente de confirmación del usuario.

## Micrófono compartido con Dictado

La selección guardada en Dictado se lee al iniciar Live y se transmite hasta el proceso Python. La lectura pertenece a transcription y funciona también con el módulo desactivado. La selección por nombre exige una entrada única, sin confundir salidas ni coincidencias parciales. Los cambios se aplican al iniciar la siguiente sesión Live.

El flujo de captura admite entradas multicanal y conserva el canal con mayor energía e histéresis de 6 dB, siguiendo el criterio de Dictado. Se verifica nombre explícito, entrada del sistema, nombres ausentes/ambiguos, canales vacíos/opuestos y continuidad del canal seleccionado. El test WebRTC del worker exige que la entrada simulada elegida sea la configurada como micrófono de Dictado.

Verificación del cambio de micrófono completada con ocho pruebas Python, cinco pruebas Rust enfocadas, compilación del backend, Clippy de los crates afectados con warnings denegados, formato e invariantes. El paquete release se reconstruyó y pasó la firma local. La captura física sigue pendiente de escucha en la aplicación.
