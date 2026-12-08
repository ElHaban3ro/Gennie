//! Entrada de audio autorizada; los bytes solo viven durante descarga/transcripción.
use crate::{Store, channels::Integration};
use gennie_core::Result;
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(crate) const MAX_BYTES: usize = 20 * 1024 * 1024;
pub(crate) type Download = dyn Fn(&str, &AtomicBool) -> Result<Vec<u8>> + Send + Sync;
pub(crate) type Transcribe = dyn Fn(&[u8], Arc<AtomicBool>) -> Result<String> + Send + Sync;
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Audio {
    pub file_id: String,
    pub duration: u32,
    pub file_size: Option<u64>,
    pub file_name: Option<String>,
    pub mime_type: Option<String>,
}
pub(crate) struct Ingress {
    pub reference: String,
    pub download: Option<Arc<Download>>,
    pub store: Store,
    pub bot: i64,
    pub user: i64,
    pub id: i64,
}
pub(crate) struct Prepared {
    pub text: String,
    pub file: Option<crate::attachments::Attachment>,
}
impl Ingress {
    pub fn transcribe(
        &self,
        integration: &Integration,
        caption: &str,
        channel_key: &str,
        stop: Arc<AtomicBool>,
    ) -> std::result::Result<Prepared, String> {
        let work = || -> Result<Prepared> {
            let audio: Audio = serde_json::from_str(&self.reference)
                .map_err(|_| "Referencia de audio inválida")?;
            audio.validate()?;
            let transcribe = integration
                .transcribe
                .as_ref()
                .ok_or("La transcripción local no está disponible")?;
            let download = self
                .download
                .as_ref()
                .ok_or("La descarga de audio no está disponible")?;
            self.allowed(&stop)?;
            let bytes = download(&audio.file_id, &stop).map_err(
                |_| "No se pudo descargar el audio de Telegram. Puedes volver a enviarlo",
            )?;
            if bytes.is_empty() || bytes.len() > MAX_BYTES {
                return Err("El audio está vacío o supera 20 MiB".into());
            }
            self.allowed(&stop)?;
            let file = if let Some(root) = &integration.media_root {
                let kind = if bytes.starts_with(b"OggS") {
                    crate::attachments::Kind::Voice
                } else {
                    crate::attachments::Kind::Audio
                };
                let description = crate::attachments::FileDescription {
                    kind,
                    name: audio.file_name.clone().unwrap_or_else(|| {
                        if kind == crate::attachments::Kind::Voice {
                            "audio.ogg".into()
                        } else {
                            "audio.mp3".into()
                        }
                    }),
                    mime_type: audio.mime_type.clone().unwrap_or_else(|| {
                        if kind == crate::attachments::Kind::Voice {
                            "audio/ogg".into()
                        } else {
                            "audio/mpeg".into()
                        }
                    }),
                };
                Some(crate::attachments::receive(
                    &self.store,
                    channel_key,
                    root,
                    &format!("{}:audio", self.id),
                    description,
                    &bytes,
                )?)
            } else {
                None
            };
            let transcript = transcribe(&bytes, stop.clone())?;
            self.allowed(&stop)?;
            let transcript = transcript.trim();
            if transcript.is_empty() {
                return Err("No se reconocieron palabras en el audio".into());
            }
            let text = if caption.trim().is_empty() {
                transcript.to_string()
            } else {
                format!("{caption}\n\n{transcript}")
            };
            if text.len() > 16_384 {
                return Err("La transcripción es demasiado larga; envía un audio más corto".into());
            }
            self.store
                .save_transcript(self.bot, self.user, self.id, &text)?;
            Ok(Prepared { text, file })
        };
        work().map_err(|error| format!("No pude procesar tu audio. {error}"))
    }
    fn allowed(&self, stop: &AtomicBool) -> Result<()> {
        if stop.load(Ordering::Acquire) {
            return Err("La transcripción se canceló".into());
        }
        self.store
            .audio_allowed(self.bot, self.user, self.id)
            .map_err(|_| "El acceso al chat fue retirado o la petición terminó".into())
    }
}
impl Audio {
    pub fn validate(&self) -> Result<()> {
        if self.duration > 300 {
            return Err("El audio supera cinco minutos; envíalo en partes más cortas".into());
        }
        if self.file_size.is_some_and(|n| n > MAX_BYTES as u64) {
            return Err("El audio supera 20 MiB; envía uno más pequeño".into());
        }
        if self.file_id.is_empty()
            || self.file_id.len() > 1024
            || !self
                .file_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err("Referencia de audio inválida".into());
        }
        Ok(())
    }
}
pub(crate) fn file_path_allowed(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
}
pub(crate) fn read_download(mut reader: impl std::io::Read, stop: &AtomicBool) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 32768];
    loop {
        if stop.load(Ordering::Acquire) {
            return Err("Descarga cancelada".into());
        }
        let read = reader
            .read(&mut buffer)
            .map_err(|_| "No se pudo leer el audio")?;
        if read == 0 {
            break;
        }
        if bytes.len() + read > MAX_BYTES {
            return Err("Audio demasiado grande".into());
        }
        bytes.extend_from_slice(&buffer[..read]);
    }
    if bytes.is_empty() {
        return Err("Audio vacío".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    #[test]
    fn only_relative_telegram_file_paths_are_accepted() {
        assert!(file_path_allowed("voice/file_123.oga"));
        for path in [
            "/tmp/audio",
            "../token",
            "voice/../token",
            "https://evil/a",
            "voice/%2e%2e/a",
            "voice//a",
            "voice/a?token=x",
            "voice/a\\b",
        ] {
            assert!(!file_path_allowed(path), "{path}");
        }
    }
    #[test]
    fn downloads_are_bounded_even_without_length_metadata_and_can_be_cancelled() {
        let stop = AtomicBool::new(false);
        assert!(read_download(std::io::repeat(0).take(MAX_BYTES as u64 + 1), &stop).is_err());
        assert!(read_download(&[][..], &stop).is_err());
        stop.store(true, Ordering::Release);
        assert!(read_download(&b"audio"[..], &stop).is_err());
        assert!(
            Audio {
                file_id: "../bad".into(),
                duration: 1,
                file_size: None,
                file_name: None,
                mime_type: None,
            }
            .validate()
            .is_err()
        );
    }
}
