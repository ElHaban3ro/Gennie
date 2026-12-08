# Audio de Telegram y transcripción local — 8 de diciembre de 2026

Implementación: `voice` y `audio` entran en el diario de Telegram, con transcripción por la API pública de Transcripción inyectada en bootstrap. Usa el mismo Nemotron verificado y los parámetros del dictado. El texto completo se guarda antes de invocar al mismo hilo conversacional. El audio no se guarda en SQLite ni se envía a un servicio ASR remoto; el texto sigue el flujo habitual del proveedor conversacional.

## Comprobaciones

- `cargo test --workspace --locked`: 648 aprobadas, cero fallos y 75 optativas omitidas.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`, formato, invariantes y `git diff --check`: correctos.
- `./scripts/dev.sh --build-only`: binario actualizado, sin iniciar Gennie sobre la base personal.
- Telegram: 28 pruebas, incluidas notas de voz/archivos de audio, caption que empieza con `/new`, perfil y tema originales, respuesta formateada, transcripción de más de 360 caracteres, una sola descarga ante duplicados, aprobación/revocación, cancelación/join y errores sin invocar al bot.
- `cargo test --workspace --locked real_decoder_accepts_ogg_and_rejects_invalid_and_overlong_audio -- --ignored --nocapture`: aprobada (0,69 s). FFmpeg 9.0.2 decodifica OGG/Opus y M4A/AAC; rechaza texto, listas externas y 301 segundos de audio sintético. El decoder de producción solo recibe el descriptor del archivo y admite protocolo `fd`, conservando seek sin permitir otras rutas o red.
- `GENNIE_TEST_TRANSCRIPTION_HELPER=/Users/fer/Documents/Projects/Fer/Dev/soc/target/debug/gennie cargo test --workspace --locked real_voice_note_transcribes_with_the_local_model -- --ignored --nocapture`: aprobada (5,49 s). Voz española sintética generada a archivo con Paulina, codificada como OGG/Opus y procesada por el helper real/Nemotron instalado. Conserva más de 360 caracteres y reconoce la frase de cierre. No abre micrófono ni reproduce sonido.

## Límites de la evidencia

La entrada/salida de Telegram se prueba con transporte simulado; la decodificación y el ASR se ejecutaron realmente con archivos sintéticos. No se consultaron updates del bot ni se enviaron mensajes a una cuenta real. No se reinició la instancia personal. El binario actualizado se carga al volver a abrir Gennie.

La transcripción requiere módulo/preferencia activos, modelo preparado y FFmpeg con soporte `fd` en PATH. Límites: 20 MiB y cinco minutos, hasta 16 KiB de texto, descarga HTTPS con timeout de nueve segundos por petición. Falta de requisitos, texto vacío o errores producen un aviso en el destino original. Ninguna prueba certifica precisión universal del reconocimiento.

Resultados y logs locales: `.verification/telegram-audio/{results.json,workspace.log,clippy.log,build.log,decoder-real.log,asr-real.log}`. Los temporales y procesos de las sondas son propios y se retiran al terminar; no se usa SQLite personal ni se consume inferencia conversacional.
