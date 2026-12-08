//! Adjuntos del canal: archivos privados y entrega por el mismo diario durable.
use crate::{Controller, Store};
use gennie_core::Result;
use gennie_db::params;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
pub const MAX_UPLOAD: usize = 50 * 1024 * 1024;
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Photo,
    Document,
    Video,
    Animation,
    Audio,
    Voice,
    VideoNote,
    Sticker,
}
impl Kind {
    pub(crate) fn method(self) -> (&'static str, &'static str) {
        match self {
            Self::Photo => ("sendPhoto", "photo"),
            Self::Document => ("sendDocument", "document"),
            Self::Video => ("sendVideo", "video"),
            Self::Animation => ("sendAnimation", "animation"),
            Self::Audio => ("sendAudio", "audio"),
            Self::Voice => ("sendVoice", "voice"),
            Self::VideoNote => ("sendVideoNote", "video_note"),
            Self::Sticker => ("sendSticker", "sticker"),
        }
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Attachment {
    pub id: i64,
    pub kind: Kind,
    pub name: String,
    pub mime_type: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub caption: String,
    pub digest: String,
}
#[derive(Debug, Serialize)]
pub struct Receipt {
    pub attachment: Attachment,
    pub status: String,
    pub message_id: Option<i64>,
}
struct PendingFile {
    path: PathBuf,
    keep: bool,
}
impl Drop for PendingFile {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(&self.path);
        }
    }
}
pub(crate) fn safe_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| {
            if matches!(c, '/' | '\\' | '"') {
                '_'
            } else {
                c
            }
        })
        .take(180)
        .collect();
    if name.trim().is_empty() || name == "." || name == ".." {
        "archivo".into()
    } else {
        name
    }
}
fn snapshot(root: &Path, bytes: &[u8]) -> Result<PendingFile> {
    if bytes.is_empty() || bytes.len() > MAX_UPLOAD {
        return Err("El archivo está vacío o supera 50 MiB".into());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(root)?;
    let root = root.canonicalize()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    for counter in 0..32 {
        let path = root.join(format!(
            "attachment-{}-{stamp}-{counter}",
            std::process::id()
        ));
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut file) => {
                let pending = PendingFile { path, keep: false };
                file.write_all(bytes)?;
                file.sync_all()?;
                return Ok(pending);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err("No se pudo guardar el adjunto".into())
}
pub(crate) fn bounded_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    if !fs::metadata(path)?.is_file() {
        return Err("Solo se pueden adjuntar archivos regulares".into());
    }
    let file = fs::File::open(path)?;
    if !file.metadata()?.is_file() || file.metadata()?.len() > limit as u64 {
        return Err("El archivo no es regular o supera el límite de Telegram".into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() > limit {
        return Err("El archivo está vacío o supera el límite de Telegram".into());
    }
    Ok(bytes)
}
fn row(row: &gennie_db::SqliteConnection, id: i64, key: Option<&str>) -> Result<Attachment> {
    let tuple:(String,String,String,String,i64,String,String)=row.query_row("SELECT kind,name,mime_type,path,bytes,caption,digest FROM telegram_attachments WHERE id=?1 AND (?2 IS NULL OR channel_key=?2)",params![id,key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?)))?;
    Ok(Attachment {
        id,
        kind: serde_json::from_value(serde_json::Value::String(tuple.0))?,
        name: tuple.1,
        mime_type: tuple.2,
        path: tuple.3.into(),
        bytes: u64::try_from(tuple.4)?,
        caption: tuple.5,
        digest: tuple.6,
    })
}
impl Store {
    pub(crate) fn attachment_for_delivery(&self, id: i64) -> Result<Attachment> {
        self.0.with_connection(|c| row(c, id, None))
    }
    fn route_allowed(&self, key: &str) -> Result<()> {
        self.0.with_connection(|c| {let allowed:bool=c.query_row("SELECT EXISTS(SELECT 1 FROM telegram_channel_routes r JOIN telegram_users u ON u.bot_id=r.bot_id AND u.user_id=r.user_id WHERE r.channel_key=?1 AND u.access='approved')",[key],|r|r.get(0))?;if !allowed {return Err("No hay un chat de Telegram autorizado para esta operación".into());}Ok(())})
    }
}
impl Controller {
    pub fn attachment(&self, key: &str, id: i64) -> Result<Attachment> {
        self.store.route_allowed(key)?;
        self.store.0.with_connection(|c| row(c, id, Some(key)))
    }
    pub fn attachments(&self, key: &str) -> Result<Vec<Attachment>> {
        self.store.route_allowed(key)?;
        self.store.0.with_connection(|c|{let mut q=c.prepare("SELECT id FROM telegram_attachments WHERE channel_key=?1 ORDER BY id DESC LIMIT 100")?;let ids=q.query_map([key],|r|r.get::<_,i64>(0))?.collect::<std::result::Result<Vec<_>,_>>()?;ids.into_iter().map(|id|row(c,id,Some(key))).collect()})
    }
    pub fn attachment_receipt(&self, key: &str, id: i64) -> Result<Receipt> {
        let attachment = self.attachment(key, id)?;
        self.store.0.with_connection(|c| {
            let (status, message_id): (String, Option<i64>) = c.query_row(
                "SELECT state,output_message_id FROM telegram_updates WHERE attachment_id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            Ok(Receipt {
                attachment,
                status,
                message_id,
            })
        })
    }
    /// `external_read_allowed` lo decide el host con los permisos efectivos, nunca el modelo.
    pub fn attach_file(
        &self,
        key: &str,
        root: &Path,
        path: &Path,
        kind: Kind,
        caption: &str,
        external_read_allowed: bool,
    ) -> Result<Receipt> {
        self.attach_file_selected(key, root, path, Some(kind), caption, external_read_allowed)
    }
    pub fn attach_file_selected(
        &self,
        key: &str,
        root: &Path,
        path: &Path,
        requested: Option<Kind>,
        caption: &str,
        external_read_allowed: bool,
    ) -> Result<Receipt> {
        self.store.route_allowed(key)?;
        if caption.encode_utf16().count() > 1024 {
            return Err("El pie del adjunto supera 1.024 caracteres".into());
        }
        let path = path
            .canonicalize()
            .map_err(|_| "No se encontró el archivo a adjuntar")?;
        let received = self.store.0.with_connection(|c| {
            let mut q = c.prepare(
                "SELECT id FROM telegram_attachments WHERE channel_key=?1 AND path=?2 LIMIT 1",
            )?;
            let id: Option<i64> = q
                .query_map(params![key, path.to_str().ok_or("Ruta inválida")?], |r| {
                    r.get(0)
                })?
                .next()
                .transpose()?;
            id.map(|id| row(c, id, Some(key))).transpose()
        })?;
        if !external_read_allowed && received.is_none() {
            return Err("No hay permiso para leer ese archivo; usa un archivo del chat o un artifact observado en este chat".into());
        }
        let bytes = bounded_file(&path, MAX_UPLOAD)?;
        let kind = requested.unwrap_or_else(|| {
            received.as_ref().map(|a| a.kind).unwrap_or_else(|| {
                if sniff_image(&bytes).is_some() && bytes.len() <= 10 * 1024 * 1024 {
                    Kind::Photo
                } else {
                    Kind::Document
                }
            })
        });
        if kind == Kind::Photo && bytes.len() > 10 * 1024 * 1024 {
            return Err("La foto supera 10 MiB; envíala como documento".into());
        }
        let name = received.map(|a| a.name).unwrap_or_else(|| {
            safe_name(
                path.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("archivo"),
            )
        });
        let mime = match kind {
            Kind::Photo => "image/jpeg",
            Kind::Video | Kind::VideoNote => "video/mp4",
            Kind::Animation => "image/gif",
            Kind::Audio => "audio/mpeg",
            Kind::Voice => "audio/ogg",
            Kind::Sticker => "image/webp",
            Kind::Document => "application/octet-stream",
        };
        let mime = sniff_image(&bytes).unwrap_or(mime);
        if matches!(kind, Kind::Sticker | Kind::VideoNote) && !caption.is_empty() {
            return Err("Este tipo de adjunto no admite pie; envía el texto aparte".into());
        }
        let hash: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut pending = snapshot(root, &bytes)?;
        let id=self.store.0.with_connection(|c|{
            let tx=c.transaction()?;
            let (bot,user,chat,topic,reply):(i64,i64,i64,i64,i64)=tx.query_row("SELECT r.bot_id,r.user_id,r.chat_id,r.topic_id,r.reply_to_message_id FROM telegram_channel_routes r JOIN telegram_users u ON u.bot_id=r.bot_id AND u.user_id=r.user_id WHERE r.channel_key=?1 AND u.access='approved'",[key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
            let dedupe=format!("{reply}:{kind:?}:{hash}:{name}:{caption}");
            let exists:Option<i64>={let mut q=tx.prepare("SELECT id FROM telegram_attachments WHERE channel_key=?1 AND direction='outgoing' AND dedupe_key=?2")?;q.query_map(params![key,dedupe],|r|r.get(0))?.next().transpose()?};
            if let Some(id)=exists {return Ok(id);}
            let kind=serde_json::to_value(kind)?.as_str().ok_or("Tipo de adjunto inválido")?.to_string();
            tx.execute("INSERT INTO telegram_attachments(channel_key,direction,kind,name,mime_type,path,bytes,caption,dedupe_key,digest) VALUES(?1,'outgoing',?2,?3,?4,?5,?6,?7,?8,?9)",params![key,kind,name,mime,pending.path.to_str().ok_or("Ruta inválida")?,i64::try_from(bytes.len())?,caption,dedupe,hash])?;
            let id=tx.last_insert_rowid();
            let update:i64=tx.query_row("SELECT min(coalesce(min(update_id),0),0)-1 FROM telegram_updates WHERE bot_id=?1",[bot],|r|r.get(0))?;
            tx.execute("INSERT INTO telegram_updates(bot_id,update_id,user_id,chat_id,topic_id,reply_to_message_id,reply,state,attachment_id) VALUES(?1,?2,?3,?4,?5,?6,?7,'ready',?8)",params![bot,update,user,chat,topic,reply,caption,id])?;
            tx.commit()?;pending.keep=true;Ok(id)
        })?;
        self.shared.changed();
        self.attachment_receipt(key, id)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Remote {
    file_id: String,
    file_size: Option<u64>,
    name: String,
    mime_type: String,
    kind: Kind,
}
#[derive(Default, Deserialize, Serialize)]
pub(crate) struct Incoming {
    pub(crate) files: Vec<Remote>,
    pub(crate) data: std::collections::BTreeMap<String, serde_json::Value>,
}
impl Incoming {
    pub(crate) fn is_empty(&self) -> bool {
        self.files.is_empty() && self.data.is_empty()
    }
}
pub(crate) fn incoming(message: &crate::api::Message) -> Incoming {
    let mut result = Incoming::default();
    for (key, kind, name, mime) in [
        ("photo", Kind::Photo, "foto.jpg", "image/jpeg"),
        (
            "document",
            Kind::Document,
            "archivo",
            "application/octet-stream",
        ),
        ("video", Kind::Video, "video.mp4", "video/mp4"),
        ("animation", Kind::Animation, "animacion.gif", "image/gif"),
        (
            "video_note",
            Kind::VideoNote,
            "videomensaje.mp4",
            "video/mp4",
        ),
        ("sticker", Kind::Sticker, "sticker.webp", "image/webp"),
    ] {
        let Some(value) = message.extra.get(key) else {
            continue;
        };
        let value = if key == "photo" {
            value.as_array().and_then(|items| {
                items.iter().max_by_key(|item| {
                    item["width"].as_u64().unwrap_or(0) * item["height"].as_u64().unwrap_or(0)
                })
            })
        } else {
            Some(value)
        };
        let Some(value) = value else { continue };
        let (name, mime) = if key == "sticker" && value["is_animated"] == true {
            ("sticker.tgs", "application/x-tgsticker")
        } else if key == "sticker" && value["is_video"] == true {
            ("sticker.webm", "video/webm")
        } else if key == "animation" && value["mime_type"] == "video/mp4" {
            ("animacion.mp4", "video/mp4")
        } else {
            (name, mime)
        };
        result.files.push(Remote {
            file_id: value["file_id"].as_str().unwrap_or_default().into(),
            file_size: value["file_size"].as_u64(),
            name: safe_name(value["file_name"].as_str().unwrap_or(name)),
            mime_type: clean_mime(value["mime_type"].as_str().unwrap_or(mime)),
            kind,
        });
        if let Some(preview) = value.get("thumbnail").filter(|v| v["file_id"].is_string()) {
            result.files.push(Remote {
                file_id: preview["file_id"].as_str().unwrap_or_default().into(),
                file_size: preview["file_size"].as_u64(),
                name: "vista-previa.jpg".into(),
                mime_type: "image/jpeg".into(),
                kind: Kind::Photo,
            });
        }
    }
    // Extensiones futuras con archivo propio conservan transporte genérico, sin ignorarse.
    for (key, value) in &message.extra {
        if matches!(
            key.as_str(),
            "photo" | "document" | "video" | "animation" | "video_note" | "sticker"
        ) {
            continue;
        }
        if let Some(id) = value.get("file_id").and_then(|id| id.as_str()) {
            result.files.push(Remote {
                file_id: id.into(),
                file_size: value["file_size"].as_u64(),
                name: safe_name(value["file_name"].as_str().unwrap_or("adjunto.bin")),
                mime_type: value["mime_type"]
                    .as_str()
                    .unwrap_or("application/octet-stream")
                    .into(),
                kind: Kind::Document,
            });
        }
    }
    if !result.files.is_empty()
        && let Some(group) = message
            .extra
            .get("media_group_id")
            .filter(|v| v.is_string())
    {
        result.data.insert("media_group_id".into(), group.clone());
    }
    for name in [
        "contact",
        "location",
        "venue",
        "poll",
        "dice",
        "story",
        "paid_media",
    ] {
        if let Some(data) = message.extra.get(name) {
            result.data.insert(name.into(), data.clone());
        }
    }
    for file in &mut result.files {
        file.mime_type = clean_mime(&file.mime_type);
    }
    result
}
pub(crate) struct Ingress {
    pub reference: String,
    pub download: Option<std::sync::Arc<crate::audio::Download>>,
    pub store: Store,
    pub bot: i64,
    pub user: i64,
    pub id: i64,
    pub root: Option<PathBuf>,
}
impl Ingress {
    pub fn prepare(
        &self,
        request: &mut crate::channels::Request,
        integration: &crate::channels::Integration,
        stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<()> {
        let incoming: Incoming =
            serde_json::from_str(&self.reference).map_err(|_| "Adjunto inválido")?;
        let mut descriptions = Vec::new();
        for (part, remote) in incoming.files.iter().enumerate() {
            self.check(&stop)?;
            if remote
                .file_size
                .is_some_and(|n| n > crate::audio::MAX_BYTES as u64)
            {
                return Err("El adjunto supera el límite de descarga de 20 MiB de Telegram".into());
            }
            if remote.file_id.is_empty()
                || remote.file_id.len() > 1024
                || !remote
                    .file_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                return Err("Referencia de adjunto inválida".into());
            }
            let root = self
                .root
                .as_ref()
                .ok_or("No se configuró el almacenamiento de adjuntos")?;
            let download = self
                .download
                .as_ref()
                .ok_or("La descarga de adjuntos no está disponible")?;
            let bytes = download(&remote.file_id, &stop)
                .map_err(|_| "No se pudo descargar el adjunto de Telegram")?;
            if bytes.len() > crate::audio::MAX_BYTES {
                return Err("El adjunto supera 20 MiB".into());
            }
            self.check(&stop)?;
            let attachment = receive(
                &self.store,
                &request.channel_key,
                root,
                &format!("{}:{part}", self.id),
                FileDescription {
                    kind: remote.kind,
                    name: remote.name.clone(),
                    mime_type: remote.mime_type.clone(),
                },
                &bytes,
            )?;
            let id = attachment.id;
            if matches!(
                sniff_image(&bytes),
                Some("image/png" | "image/jpeg" | "image/webp")
            ) {
                let preview = preview_bytes(&bytes)?;
                request
                    .images
                    .push(format!("data:image/jpeg;base64,{preview}"));
            }
            if remote.mime_type.starts_with("audio/") {
                let transcribe = integration
                    .transcribe
                    .as_ref()
                    .ok_or("La transcripción local no está disponible")?;
                let text = transcribe(&bytes, stop.clone())?;
                if text.trim().is_empty() {
                    return Err("No se reconocieron palabras en el audio adjunto".into());
                }
                if !text.trim().is_empty() {
                    request
                        .text
                        .push_str(&format!("\n\nTranscripción del audio adjunto:\n{text}"));
                }
            }
            descriptions.push(serde_json::json!({"id":id,"name":remote.name,"type":remote.mime_type,"kind":remote.kind,"bytes":bytes.len()}));
        }
        self.check(&stop)?;
        let shared: std::collections::BTreeMap<_, _> = incoming
            .data
            .iter()
            .filter(|(key, _)| key.as_str() != "media_group_id")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !shared.is_empty() {
            let root = self
                .root
                .as_ref()
                .ok_or("No se configuró el almacenamiento de adjuntos")?;
            let bytes = serde_json::to_vec(&shared)?;
            let file = receive(
                &self.store,
                &request.channel_key,
                root,
                &format!("{}:shared", self.id),
                FileDescription {
                    kind: Kind::Document,
                    name: "datos-compartidos.json".into(),
                    mime_type: "application/json".into(),
                },
                &bytes,
            )?;
            let id = file.id;
            descriptions.push(serde_json::json!({"id":id,"name":"datos-compartidos.json","type":"application/json","kind":"document","bytes":bytes.len()}));
        }
        let shared_data = if serde_json::to_vec(&shared)?.len() > 16_384 {
            serde_json::json!({"note":"Consulta datos-compartidos.json para leer el contenido completo"})
        } else {
            serde_json::to_value(&shared)?
        };
        let data = serde_json::json!({"files":descriptions,"shared_data":shared_data});
        request.attachment_context = Some(data.to_string());
        let mut labels: Vec<String> = incoming
            .files
            .iter()
            .map(|file| file.name.clone())
            .collect();
        for key in shared.keys() {
            labels.push(
                match key.as_str() {
                    "contact" => "Contacto compartido",
                    "location" => "Ubicación compartida",
                    "venue" => "Lugar compartido",
                    "poll" => "Encuesta compartida",
                    "dice" => "Dado compartido",
                    "story" => "Historia compartida",
                    "paid_media" => "Contenido de pago compartido",
                    _ => "Datos compartidos",
                }
                .into(),
            );
        }
        request
            .text
            .push_str(&format!("\n\n[Adjuntos: {}]", labels.join(", ")));
        if request.text.len() > 16_384 {
            return Err(
                "El texto del grupo supera el límite; envía menos archivos por petición".into(),
            );
        }
        self.store
            .save_transcript(self.bot, self.user, self.id, &request.text)?;
        self.store.0.with_connection(|c| {
            c.execute(
                "UPDATE telegram_updates SET media_input=NULL WHERE id=?1 AND state='processing'",
                [self.id],
            )?;
            Ok(())
        })?;
        Ok(())
    }
    fn check(&self, stop: &std::sync::atomic::AtomicBool) -> Result<()> {
        if stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Se canceló el adjunto".into());
        }
        self.store.audio_allowed(self.bot, self.user, self.id)
    }
}
pub fn sniff_image(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

/// Vista para el modelo, acotada y separada del archivo original descargable.
pub fn preview_image(path: &Path) -> Result<String> {
    preview_bytes(&bounded_file(path, crate::audio::MAX_BYTES)?)
}
pub fn preview_bytes(bytes: &[u8]) -> Result<String> {
    use base64::Engine;
    if bytes.is_empty() || bytes.len() > crate::audio::MAX_BYTES {
        return Err("La imagen supera el límite".into());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let image = reader
        .decode()
        .map_err(|_| "La imagen no es válida o supera el tamaño admitido")?;
    for side in [1600, 1000, 600] {
        let mut jpeg = Vec::new();
        let thumbnail = image.thumbnail(side, side).to_rgba8();
        let mut opaque = image::RgbaImage::from_pixel(
            thumbnail.width(),
            thumbnail.height(),
            image::Rgba([255, 255, 255, 255]),
        );
        image::imageops::overlay(&mut opaque, &thumbnail, 0, 0);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 80).encode_image(&opaque)?;
        if jpeg.len() <= 2 * 1024 * 1024 {
            return Ok(base64::engine::general_purpose::STANDARD.encode(jpeg));
        }
    }
    Err("La vista de la imagen supera el límite".into())
}

impl Controller {
    pub fn attachment_bytes(&self, key: &str, id: i64) -> Result<Vec<u8>> {
        self.attachment(key, id)?.read_verified()
    }
    pub fn channel_profile(&self, key: &str) -> Result<Option<String>> {
        self.store.route_allowed(key)?;
        self.store.0.with_connection(|c|Ok(c.query_row("SELECT u.profile_id FROM telegram_channel_routes r JOIN telegram_users u ON u.bot_id=r.bot_id AND u.user_id=r.user_id WHERE r.channel_key=?1 AND u.access='approved'",[key],|r|r.get(0))?))
    }
}

pub(crate) fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
impl Attachment {
    pub fn read_verified(&self) -> Result<Vec<u8>> {
        let bytes = bounded_file(&self.path, MAX_UPLOAD)?;
        if bytes.len() as u64 != self.bytes || digest(&bytes) != self.digest {
            return Err(
                "El adjunto cambió desde su registro; no se enviará ni leerá como el original"
                    .into(),
            );
        }
        Ok(bytes)
    }
}

pub(crate) struct FileDescription {
    pub kind: Kind,
    pub name: String,
    pub mime_type: String,
}
pub(crate) fn receive(
    store: &Store,
    key: &str,
    root: &Path,
    source: &str,
    description: FileDescription,
    bytes: &[u8],
) -> Result<Attachment> {
    store.route_allowed(key)?;
    let mut file = snapshot(root, bytes)?;
    let hash = digest(bytes);
    let result=store.0.with_connection(|c|{
        let tx=c.transaction()?;
        let allowed:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM telegram_channel_routes r JOIN telegram_users u ON u.bot_id=r.bot_id AND u.user_id=r.user_id WHERE r.channel_key=?1 AND u.access='approved')",[key],|r|r.get(0))?;
        if !allowed{return Err("El acceso al chat fue retirado".into());}
        let kind=serde_json::to_value(description.kind)?.as_str().ok_or("Tipo inválido")?.to_string();
        tx.execute("INSERT OR IGNORE INTO telegram_attachments(channel_key,direction,kind,name,mime_type,path,bytes,dedupe_key,digest) VALUES(?1,'incoming',?2,?3,?4,?5,?6,?7,?8)",params![key,kind,safe_name(&description.name),description.mime_type,file.path.to_str().ok_or("Ruta inválida")?,i64::try_from(bytes.len())?,source,hash])?;
        let id:i64=tx.query_row("SELECT id FROM telegram_attachments WHERE channel_key=?1 AND direction='incoming' AND dedupe_key=?2",params![key,source],|r|r.get(0))?;
        let result=row(&tx,id,Some(key))?;let keep=result.path==file.path;tx.commit()?;file.keep=keep;Ok(result)
    })?;
    Ok(result)
}

impl Controller {
    /// Recupera únicamente texto confirmado por el procesamiento local de este adjunto.
    pub fn attachment_transcript(&self, key: &str, id: i64) -> Result<Option<String>> {
        self.store.route_allowed(key)?;
        self.store.0.with_connection(|c|{
            let mut q=c.prepare("SELECT q.input FROM telegram_attachments a JOIN telegram_channel_routes r ON r.channel_key=a.channel_key JOIN telegram_updates q ON CAST(q.id AS TEXT)=substr(a.dedupe_key,1,instr(a.dedupe_key,':')-1) AND q.bot_id=r.bot_id AND q.user_id=r.user_id AND q.chat_id=r.chat_id AND q.topic_id=r.topic_id WHERE a.id=?1 AND a.channel_key=?2 AND a.direction='incoming' AND q.audio_input IS NULL AND q.media_input IS NULL AND q.input IS NOT NULL AND q.state NOT IN ('ignored','failed')")?;
            Ok(q.query_map(params![id,key],|r|r.get(0))?.next().transpose()?)
        })
    }
}

fn clean_mime(value: &str) -> String {
    let mime = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if mime.len() <= 128
        && mime.contains('/')
        && mime
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'+' | b'-' | b'_'))
    {
        mime
    } else {
        "application/octet-stream".into()
    }
}
