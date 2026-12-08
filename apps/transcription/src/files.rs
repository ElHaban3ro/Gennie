//! Transcripción de adjuntos con el mismo modelo local, sin abrir el micrófono.
use crate::{Event, model, process::Process, settings};
use gennie_core::Result;
use gennie_db::Database;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
const MAX_SAMPLES: usize = 16_000 * 300;
const MAX_BYTES: usize = 20 * 1024 * 1024;

struct Temporary(PathBuf);
impl Temporary {
    fn new() -> Result<Self> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        for counter in 0..32 {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "gennie-audio-{}-{stamp}-{counter}",
                std::process::id()
            ));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err("No se pudo preparar el audio temporal".into()),
            }
        }
        Err("No se pudo preparar el audio temporal".into())
    }
}
impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Decoder(Child);
impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn cancelled(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Acquire) {
        return Err("La transcripción se canceló".into());
    }
    Ok(())
}
fn decode(bytes: &[u8], directory: &Path, stop: &AtomicBool) -> Result<PathBuf> {
    cancelled(stop)?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err("El audio está vacío o supera 20 MiB".into());
    }
    let input = directory.join("input.audio");
    let output = directory.join("decoded.pcm");
    fs::write(&input, bytes).map_err(|_| "No se pudo preparar el audio temporal")?;
    let encoded = fs::File::open(&input).map_err(|_| "No se pudo abrir el audio temporal")?;
    let child = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-hide_banner",
            "-loglevel",
            "error",
            "-protocol_whitelist",
            "fd",
            "-format_whitelist",
            "ogg,mp3,wav,mov,matroska,webm,aac,flac,aiff",
            "-i",
            "fd:",
        ])
        .args([
            "-map", "0:a:0", "-vn", "-sn", "-dn", "-threads", "1", "-t", "301", "-fs", "19264000",
            "-ac", "1", "-ar", "16000", "-f", "f32le",
        ])
        .arg(&output)
        .stdin(Stdio::from(encoded))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "No se encontró FFmpeg para leer el audio. Instálalo y vuelve a intentarlo")?;
    let mut decoder = Decoder(child);
    let started = Instant::now();
    loop {
        cancelled(stop)?;
        if let Some(status) = decoder
            .0
            .try_wait()
            .map_err(|_| "No se pudo comprobar la lectura del audio")?
        {
            if !status.success() {
                return Err(
                    "El archivo de audio no es válido o su formato no es compatible".into(),
                );
            }
            break;
        }
        if started.elapsed() > Duration::from_secs(30) {
            return Err("La lectura del audio agotó el tiempo disponible".into());
        }
        if output
            .metadata()
            .is_ok_and(|m| m.len() > (MAX_SAMPLES * 4) as u64)
        {
            return Err("El audio supera cinco minutos; envíalo en partes más cortas".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let length = output
        .metadata()
        .map_err(|_| "No se pudo leer el audio convertido")?
        .len();
    if length == 0 || length % 4 != 0 {
        return Err("No se encontró sonido en el archivo".into());
    }
    if length > (MAX_SAMPLES * 4) as u64 {
        return Err("El audio supera cinco minutos; envíalo en partes más cortas".into());
    }
    fs::remove_file(input).map_err(|_| "No se pudo retirar el audio temporal")?;
    Ok(output)
}
pub(crate) fn transcribe(db: &Database, bytes: &[u8], stop: Arc<AtomicBool>) -> Result<String> {
    cancelled(&stop)?;
    if !settings::load(db)
        .map_err(|_| "No se pudieron leer los ajustes de transcripción")?
        .enabled
    {
        return Err("La transcripción local está desactivada en Ajustes".into());
    }
    let path = model::path()?;
    if !model::ready(&path) {
        return Err(
            "Prepara el modelo local desde Ajustes → Transcripción y vuelve a enviar el audio"
                .into(),
        );
    }
    let temporary = Temporary::new()?;
    let pcm = decode(bytes, &temporary.0, &stop)?;
    let mut process =
        Process::spawn_file(&path, &pcm).map_err(|_| "No se pudo iniciar el transcriptor local")?;
    let mut progress = Instant::now();
    loop {
        cancelled(&stop)?;
        let exited = process.exited();
        for event in process.events() {
            progress = Instant::now();
            match event {
                Event::Text { text, finalized:true } => {
                    if !settings::load(db).map_err(|_| "No se pudieron leer los ajustes de transcripción")?.enabled { return Err("La transcripción local se desactivó durante el procesamiento".into()); }
                    return Ok(text);
                }
                Event::ModelLoaded => { fs::remove_file(&pcm).map_err(|_| "No se pudo retirar el audio temporal")?; }
                Event::Error(_) => return Err("El transcriptor local no pudo reconocer el audio; prueba con una grabación más clara o corta".into()),
                Event::NoSpeech(_) => return Err("No se reconocieron palabras en el audio".into()),
                _ => {}
            }
        }
        if exited {
            return Err("El transcriptor local terminó sin devolver texto".into());
        }
        if progress.elapsed() > Duration::from_secs(45) {
            return Err("El transcriptor local no respondió a tiempo".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
/// Solo el helper monta el motor nativo; el padre supervisa y cancela el proceso.
pub fn run_file_worker(model_path: &Path, pcm_path: &Path) -> Result<()> {
    transcribe_cpp::disable_logging();
    if !model::ready(model_path) {
        return Err("Modelo local no verificado".into());
    }
    let length = pcm_path.metadata()?.len();
    if length == 0 || length > (MAX_SAMPLES * 4) as u64 || length % 4 != 0 {
        return Err("Duración de audio inválida".into());
    }
    let bytes = fs::read(pcm_path)?;
    let samples: Vec<_> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes(b.try_into().expect("Muestra de cuatro bytes")))
        .collect();
    if samples.iter().any(|s| !s.is_finite()) {
        return Err("Audio inválido".into());
    }
    let model = transcribe_cpp::Model::load(model_path)?;
    crate::worker::emit(Event::ModelLoaded);
    let mut session = model.session_with(&transcribe_cpp::SessionOptions {
        n_threads: 2,
        ..Default::default()
    })?;
    let (run, options) = crate::worker::recognition_options();
    let mut stream = session.stream(&run, &options)?;
    for frame in samples.chunks(16_000) {
        stream.feed(frame)?;
        crate::worker::emit(Event::Heartbeat);
    }
    stream.finalize()?;
    let text = stream.text().display();
    if text.trim().is_empty() {
        crate::worker::emit(Event::NoSpeech("No se reconocieron palabras".into()));
    } else if text.len() > 16_384 {
        return Err("La transcripción supera el límite del chat".into());
    } else {
        crate::worker::emit(Event::Text {
            text,
            finalized: true,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gennie_core::AppModule;
    #[test]
    fn temporary_audio_is_private_and_removed_on_error_or_completion() {
        let path;
        {
            let temp = Temporary::new().unwrap();
            path = temp.0.clone();
            fs::write(path.join("audio"), b"private").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o700);
            }
        }
        assert!(!path.exists());
    }
    #[test]
    fn disabled_transcription_and_cancellation_do_not_start_a_decoder_or_model() {
        let db = Database::memory().unwrap();
        db.migrate(
            "transcription",
            crate::TranscriptionModule::default().migrations(),
        )
        .unwrap();
        db.with_connection(|c| {
            c.execute("UPDATE transcription_preferences SET enabled=0", [])?;
            Ok(())
        })
        .unwrap();
        let message = transcribe(&db, b"fixture", Arc::new(AtomicBool::new(false)))
            .unwrap_err()
            .to_string();
        assert!(message.contains("desactivada"));
        assert!(
            transcribe(&db, b"fixture", Arc::new(AtomicBool::new(true)))
                .unwrap_err()
                .to_string()
                .contains("canceló")
        );
        let temporary = Temporary::new().unwrap();
        assert!(decode(&[], &temporary.0, &AtomicBool::new(false)).is_err());
        assert!(fs::read_dir(&temporary.0).unwrap().next().is_none());
    }
    #[test]
    #[ignore = "Usa FFmpeg local con audio sintético, sin modelo ni micrófono"]
    fn real_decoder_accepts_ogg_and_rejects_invalid_and_overlong_audio() {
        let temp = Temporary::new().unwrap();
        let source = temp.0.join("voice.ogg");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:a",
                "libopus",
            ])
            .arg(&source)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let bytes = fs::read(source).unwrap();
        let short = Temporary::new().unwrap();
        let pcm = decode(&bytes, &short.0, &AtomicBool::new(false)).unwrap();
        assert_eq!(pcm.metadata().unwrap().len(), 64_000);
        let m4a = temp.0.join("voice.m4a");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1",
                "-c:a",
                "aac",
            ])
            .arg(&m4a)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let mp4 = Temporary::new().unwrap();
        assert!(decode(&fs::read(m4a).unwrap(), &mp4.0, &AtomicBool::new(false)).is_ok());
        let playlist = Temporary::new().unwrap();
        assert!(
            decode(
                b"#EXTM3U\nhttps://example.invalid/private.wav\n",
                &playlist.0,
                &AtomicBool::new(false)
            )
            .is_err()
        );
        let bad = Temporary::new().unwrap();
        assert!(decode(b"not audio", &bad.0, &AtomicBool::new(false)).is_err());
        let long = temp.0.join("long.ogg");
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=16000:cl=mono",
                "-t",
                "301",
                "-c:a",
                "libopus",
            ])
            .arg(&long)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let decoded = Temporary::new().unwrap();
        let error = decode(
            &fs::read(long).unwrap(),
            &decoded.0,
            &AtomicBool::new(false),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("cinco minutos"), "{error}");
    }
    #[test]
    #[ignore = "Usa el helper compilado y el Nemotron local con voz sintética; sin Telegram ni micrófono"]
    fn real_voice_note_transcribes_with_the_local_model() {
        let helper = std::env::var_os("GENNIE_TEST_TRANSCRIPTION_HELPER")
            .expect("Ruta del binario propio compilado");
        crate::configure_helper(helper.into()).unwrap();
        assert!(
            model::ready(&model::path().unwrap()),
            "El modelo local debe estar preparado"
        );
        let temp = Temporary::new().unwrap();
        let spoken = temp.0.join("spoken.aiff");
        let ogg = temp.0.join("spoken.ogg");
        let phrase = "Buenos días. Quiero revisar mis mensajes de correo mañana por la mañana. "
            .repeat(8)
            + "Esta es la última frase.";
        let status = Command::new("/usr/bin/say")
            .args(["-v", "Paulina", "-o"])
            .arg(&spoken)
            .arg(&phrase)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let status = Command::new("ffmpeg")
            .args(["-nostdin", "-hide_banner", "-loglevel", "error", "-i"])
            .arg(&spoken)
            .args(["-c:a", "libopus"])
            .arg(&ogg)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let db = Database::memory().unwrap();
        db.migrate(
            "transcription",
            crate::TranscriptionModule::default().migrations(),
        )
        .unwrap();
        let text = transcribe(
            &db,
            &fs::read(ogg).unwrap(),
            Arc::new(AtomicBool::new(false)),
        )
        .unwrap();
        println!("Transcripción de fixture sintética: {text}");
        assert!(text.to_lowercase().contains("mensajes"));
        assert!(text.to_lowercase().contains("mañana"));
        assert!(
            text.chars().count() > 360,
            "Debe conservar más que el fragmento del dictado"
        );
        assert!(text.to_lowercase().contains("última frase"));
    }
}
