//! Cliente saliente de Telegram. Los errores de HTTP se traducen sin copiar URL o token.
use crate::attachments::Kind as AttachmentKind;
use crate::{audio::Audio, formatting::Entity};
use gennie_core::Result;
use reqwest::blocking::Client;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{io::Read, time::Duration};

#[derive(Debug, Deserialize)]
pub(crate) struct Update {
    pub update_id: i64,
    pub message: Option<Message>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Message {
    pub message_id: i64,
    pub message_thread_id: Option<i64>,
    #[serde(default)]
    pub is_topic_message: bool,
    pub chat: Chat,
    pub from: Option<User>,
    pub text: Option<String>,
    pub caption: Option<String>,
    pub voice: Option<Audio>,
    pub audio: Option<Audio>,
    pub sender_chat: Option<Value>,
    pub business_connection_id: Option<String>,
    #[serde(flatten)]
    pub extra: std::collections::BTreeMap<String, Value>,
}
#[derive(Debug, Deserialize)]
pub(crate) struct Chat {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
}
#[derive(Debug, Deserialize)]
pub(crate) struct User {
    pub id: i64,
    pub is_bot: bool,
    pub first_name: String,
    pub last_name: Option<String>,
    pub username: Option<String>,
}
#[derive(Debug, Deserialize)]
pub(crate) struct Bot {
    pub id: i64,
    pub username: Option<String>,
    #[serde(default)]
    pub has_topics_enabled: bool,
}

#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Destination {
    pub chat_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_thread_id: Option<i64>,
    #[serde(skip_serializing_if = "ReplyParameters::is_absent")]
    pub reply_parameters: ReplyParameters,
}
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct ReplyParameters {
    pub message_id: i64,
}
impl ReplyParameters {
    fn is_absent(&self) -> bool {
        self.message_id == 0
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    Unauthorized,
    Conflict,
    Rejected,
    RateLimited(u64),
    Uncertain,
}
impl Error {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Unauthorized => "Telegram rechazó el token",
            Self::Conflict => "Otro receptor de Telegram o un webhook está activo",
            Self::Rejected => "Telegram rechazó la petición",
            Self::RateLimited(_) => "Telegram limitó temporalmente el ritmo",
            Self::Uncertain => "Telegram no confirmó la petición",
        }
    }
}

pub(crate) trait Transport {
    fn send_attachment(
        &self,
        _: &Destination,
        _: &crate::attachments::Attachment,
    ) -> std::result::Result<i64, Error> {
        Err(Error::Rejected)
    }
    fn send_voice(&self, _: &Destination, _: &[u8]) -> std::result::Result<i64, Error> {
        Err(Error::Rejected)
    }
    fn audio_download(&self) -> Option<std::sync::Arc<crate::audio::Download>> {
        None
    }
    fn live_invitation(&self) -> Option<crate::live::Invite> {
        None
    }
    fn identity(&self) -> std::result::Result<Bot, Error>;
    fn updates(&self, offset: Option<i64>) -> std::result::Result<Vec<Update>, Error>;
    fn create_topic(&self, chat_id: i64, name: &str) -> std::result::Result<i64, Error>;
    fn send(
        &self,
        destination: &Destination,
        text: &str,
        entities: &[Entity],
    ) -> std::result::Result<i64, Error>;
}

#[derive(Clone)]
pub(crate) struct Api {
    client: Client,
    token: String,
}
impl Api {
    pub fn new(token: String) -> Result<Self> {
        let (id, key) = token
            .split_once(':')
            .ok_or("Formato del token de Telegram inválido")?;
        if id.parse::<i64>().ok().filter(|id| *id > 0).is_none()
            || key.is_empty()
            || !key
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        {
            return Err("Formato del token de Telegram inválido".into());
        }
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(9))
            .redirect(reqwest::redirect::Policy::none())
            .https_only(true)
            .build()
            .map_err(|_| "No se pudo preparar el cliente HTTPS de Telegram")?;
        Ok(Self { client, token })
    }

    fn post<T: DeserializeOwned>(
        &self,
        method: &str,
        body: impl Serialize,
    ) -> std::result::Result<T, Error> {
        let url = format!("https://api.telegram.org/bot{}/{method}", self.token);
        let body = serde_json::to_vec(&body).map_err(|_| Error::Rejected)?;
        let response = self
            .client
            .post(url)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .map_err(|_| Error::Uncertain)?;
        Self::decode_response(response)
    }
    fn decode_response<T: DeserializeOwned>(
        response: reqwest::blocking::Response,
    ) -> std::result::Result<T, Error> {
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        response
            .take(1_048_577)
            .read_to_end(&mut bytes)
            .map_err(|_| Error::Uncertain)?;
        if bytes.len() > 1_048_576 {
            return Err(Error::Uncertain);
        }
        let data: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Uncertain)?;
        if data["ok"] == true && (200..300).contains(&status) {
            return serde_json::from_value(data["result"].clone()).map_err(|_| Error::Uncertain);
        }
        match data["error_code"].as_u64().unwrap_or(u64::from(status)) {
            401 => Err(Error::Unauthorized),
            409 => Err(Error::Conflict),
            429 => Err(Error::RateLimited(
                data["parameters"]["retry_after"]
                    .as_u64()
                    .unwrap_or(5)
                    .clamp(1, 86_400),
            )),
            400..=499 => Err(Error::Rejected),
            _ => Err(Error::Uncertain),
        }
    }
}
impl Transport for Api {
    fn send_attachment(
        &self,
        destination: &Destination,
        attachment: &crate::attachments::Attachment,
    ) -> std::result::Result<i64, Error> {
        let bytes = attachment.read_verified().map_err(|_| Error::Rejected)?;
        self.upload(
            destination,
            (attachment.kind, &attachment.name, &attachment.caption),
            &bytes,
        )
    }
    fn send_voice(
        &self,
        destination: &Destination,
        bytes: &[u8],
    ) -> std::result::Result<i64, Error> {
        self.upload(
            destination,
            (AttachmentKind::Voice, "respuesta.ogg", ""),
            bytes,
        )
    }
    fn audio_download(&self) -> Option<std::sync::Arc<crate::audio::Download>> {
        let api = self.clone();
        Some(std::sync::Arc::new(move |id, stop| {
            api.download_audio(id, stop)
        }))
    }
    fn live_invitation(&self) -> Option<crate::live::Invite> {
        let api = self.clone();
        Some(Box::new(move |destination, url| {
            let mut body = payload(
                destination,
                "Abre GPT Live para hablar con Gennie. La invitación vence en tres minutos.",
                &[],
            );
            body["reply_markup"] =
                json!({"inline_keyboard":[[{"text":"Hablar en vivo","web_app":{"url":url}}]],});
            api.post::<Value>("sendMessage", body).map(|_| ())
        }))
    }
    fn identity(&self) -> std::result::Result<Bot, Error> {
        self.post("getMe", json!({}))
    }
    fn updates(&self, offset: Option<i64>) -> std::result::Result<Vec<Update>, Error> {
        let mut args = json!({"limit": 10, "timeout": 3, "allowed_updates": ["message"]});
        if let Some(offset) = offset {
            args["offset"] = json!(offset);
        }
        self.post("getUpdates", args)
    }
    fn create_topic(&self, chat_id: i64, name: &str) -> std::result::Result<i64, Error> {
        #[derive(Deserialize)]
        struct Topic {
            message_thread_id: i64,
        }
        let topic =
            self.post::<Topic>("createForumTopic", json!({"chat_id":chat_id,"name":name}))?;
        if topic.message_thread_id > 0 {
            Ok(topic.message_thread_id)
        } else {
            Err(Error::Uncertain)
        }
    }

    fn send(
        &self,
        destination: &Destination,
        text: &str,
        entities: &[Entity],
    ) -> std::result::Result<i64, Error> {
        #[derive(Deserialize)]
        struct Sent {
            message_id: i64,
        }
        self.post::<Sent>("sendMessage", payload(destination, text, entities))
            .and_then(|sent| {
                (sent.message_id > 0)
                    .then_some(sent.message_id)
                    .ok_or(Error::Uncertain)
            })
    }
}

// Una única construcción de payload para la API real y las pruebas, sin parse_mode.
fn payload(destination: &Destination, text: &str, entities: &[Entity]) -> Value {
    let mut value =
        json!({"text":text,"entities":entities,"link_preview_options":{"is_disabled":true}});
    let destination = serde_json::to_value(destination).expect("Destino serializable");
    value
        .as_object_mut()
        .expect("Objeto")
        .extend(destination.as_object().expect("Destino objeto").clone());
    value
}

impl Api {
    fn download_audio(
        &self,
        file_id: &str,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<u8>> {
        #[derive(Deserialize)]
        struct File {
            file_path: Option<String>,
            file_size: Option<u64>,
        }
        let file: File = self
            .post("getFile", json!({"file_id":file_id}))
            .map_err(|_| "No se pudo consultar el audio")?;
        let path = file
            .file_path
            .filter(|path| crate::audio::file_path_allowed(path))
            .ok_or("Ruta de audio inválida")?;
        if file
            .file_size
            .is_some_and(|size| size > crate::audio::MAX_BYTES as u64)
        {
            return Err("Audio demasiado grande".into());
        }
        if stop.load(std::sync::atomic::Ordering::Acquire) {
            return Err("Descarga cancelada".into());
        }
        let url = format!("https://api.telegram.org/file/bot{}/{path}", self.token);
        let response = self
            .client
            .get(url)
            .send()
            .map_err(|_| "No se pudo descargar el audio")?;
        if !response.status().is_success()
            || response
                .content_length()
                .is_some_and(|n| n > crate::audio::MAX_BYTES as u64)
        {
            return Err("Descarga de audio rechazada".into());
        }
        let bytes = crate::audio::read_download(response, stop)?;
        if file
            .file_size
            .is_some_and(|size| size != bytes.len() as u64)
        {
            return Err("Descarga de audio incompleta".into());
        }
        Ok(bytes)
    }
}

impl Api {
    fn upload(
        &self,
        destination: &Destination,
        media: (AttachmentKind, &str, &str),
        bytes: &[u8],
    ) -> std::result::Result<i64, Error> {
        let (method, _) = media.0.method();
        let (body, boundary) =
            upload_body(destination, media, bytes).map_err(|_| Error::Rejected)?;
        let response = self
            .client
            .post(format!(
                "https://api.telegram.org/bot{}/{method}",
                self.token
            ))
            .header(
                "content-type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body)
            .send()
            .map_err(|_| Error::Uncertain)?;
        #[derive(Deserialize)]
        struct Sent {
            message_id: i64,
        }
        Self::decode_response::<Sent>(response).and_then(|sent| {
            (sent.message_id > 0)
                .then_some(sent.message_id)
                .ok_or(Error::Uncertain)
        })
    }
}
fn upload_body(
    destination: &Destination,
    media: (AttachmentKind, &str, &str),
    bytes: &[u8],
) -> Result<(Vec<u8>, String)> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    upload_body_with_seed(
        destination,
        media,
        bytes,
        &format!("gennie_{}_{stamp}", std::process::id()),
    )
}
fn upload_body_with_seed(
    destination: &Destination,
    media: (AttachmentKind, &str, &str),
    bytes: &[u8],
    seed: &str,
) -> Result<(Vec<u8>, String)> {
    use std::io::Write;
    let mut fields = serde_json::to_value(destination)?
        .as_object()
        .ok_or("Destino inválido")?
        .clone();
    let (kind, filename, caption) = media;
    if !caption.is_empty() {
        let formatted = crate::formatting::Message::render(caption).bounded();
        if formatted.text.encode_utf16().count() > 1024 {
            return Err("El pie formateado supera el límite".into());
        }
        fields.insert("caption".into(), serde_json::json!(formatted.text));
        fields.insert(
            "caption_entities".into(),
            serde_json::json!(formatted.entities),
        );
    }
    let name = crate::attachments::safe_name(filename);
    let serialized = serde_json::to_string(&fields)?;
    let boundary = (0..32)
        .map(|index| {
            if index == 0 {
                seed.to_string()
            } else {
                format!("{seed}_{index}")
            }
        })
        .find(|candidate| {
            !bytes
                .windows(candidate.len())
                .any(|part| part == candidate.as_bytes())
                && !serialized.contains(candidate)
                && !name.contains(candidate)
        })
        .ok_or("No se pudo separar de forma segura el contenido del envío")?;
    let mut body = Vec::with_capacity(bytes.len() + 2048);
    for (key, value) in fields {
        let text = if let Some(text) = value.as_str() {
            text.to_string()
        } else {
            serde_json::to_string(&value)?
        };
        write!(
            body,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{key}\"\r\n\r\n{text}\r\n"
        )?;
    }
    let (_, field) = kind.method();
    write!(
        body,
        "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
    )?;
    body.extend_from_slice(bytes);
    write!(body, "\r\n--{boundary}--\r\n")?;
    Ok((body, boundary))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn send_payload_uses_explicit_entities_not_model_markup() {
        let message = crate::formatting::Message::render("🙂 **Hola** <b>literal</b>").bounded();
        let destination = Destination {
            chat_id: 42,
            message_thread_id: Some(7),
            reply_parameters: ReplyParameters { message_id: 9 },
        };
        let body = payload(&destination, &message.text, &message.entities);
        assert_eq!(body["text"], "🙂 Hola <b>literal</b>");
        assert_eq!(
            body["entities"],
            json!([{"type":"bold","offset":3,"length":4}])
        );
        assert!(body.get("parse_mode").is_none());
        assert_eq!(body["chat_id"], 42);
        assert_eq!(body["message_thread_id"], 7);
        assert_eq!(body["reply_parameters"]["message_id"], 9);
    }
    #[test]
    fn multipart_upload_preserves_binary_destination_and_safe_caption() {
        use crate::attachments::{Attachment, Kind};
        let destination = Destination {
            chat_id: 42,
            message_thread_id: Some(8),
            reply_parameters: ReplyParameters { message_id: 7 },
        };
        for (kind, method, field) in [
            (Kind::Photo, "sendPhoto", "photo"),
            (Kind::Document, "sendDocument", "document"),
            (Kind::Video, "sendVideo", "video"),
            (Kind::Animation, "sendAnimation", "animation"),
            (Kind::Audio, "sendAudio", "audio"),
            (Kind::Voice, "sendVoice", "voice"),
            (Kind::VideoNote, "sendVideoNote", "video_note"),
            (Kind::Sticker, "sendSticker", "sticker"),
        ] {
            assert_eq!(kind.method(), (method, field));
            let data = b"\0binary\xff\r\nwith bytes";
            let attachment = Attachment {
                id: 1,
                kind,
                name: "foto\"\r\nInjected: value.png".into(),
                mime_type: "application/octet-stream".into(),
                path: "unused".into(),
                bytes: data.len() as u64,
                caption: if matches!(kind, Kind::Sticker | Kind::VideoNote) {
                    String::new()
                } else {
                    "**Hola** <b>literal</b>".into()
                },
                digest: crate::attachments::digest(data),
            };
            let (body, boundary) = upload_body(
                &destination,
                (kind, &attachment.name, &attachment.caption),
                data,
            )
            .unwrap();
            let text = String::from_utf8_lossy(&body);
            assert!(text.contains(&format!(
                "name=\"{field}\"; filename=\"foto_Injected: value.png\""
            )));
            assert!(text.contains("name=\"chat_id\"\r\n\r\n42\r\n"));
            assert!(text.contains("name=\"message_thread_id\"\r\n\r\n8\r\n"));
            assert!(text.contains("{\"message_id\":7}"));
            assert!(!text.contains("parse_mode"));
            assert!(!text.contains("\r\nInjected:"));
            if !attachment.caption.is_empty() {
                assert!(text.contains("Hola <b>literal</b>"));
                assert!(text.contains("caption_entities"));
                assert!(!text.contains("**Hola**"));
            }
            assert!(body.windows(data.len()).any(|part| part == data));
            assert!(body.ends_with(format!("\r\n--{boundary}--\r\n").as_bytes()));
        }
    }
    #[test]
    fn multipart_checks_the_rendered_caption_and_sanitized_filename_for_collisions() {
        let destination = Destination {
            chat_id: 42,
            message_thread_id: None,
            reply_parameters: ReplyParameters { message_id: 3 },
        };
        for (name, caption) in [
            ("foto.png", "gen**nie**_test"),
            ("gennie_\r\ntest.png", "Texto"),
        ] {
            let attachment = crate::attachments::Attachment {
                id: 1,
                kind: crate::attachments::Kind::Photo,
                name: name.into(),
                mime_type: "image/png".into(),
                path: "unused".into(),
                bytes: 4,
                caption: caption.into(),
                digest: crate::attachments::digest(b"data"),
            };
            let (body, boundary) = upload_body_with_seed(
                &destination,
                (attachment.kind, name, caption),
                b"data",
                "gennie_test",
            )
            .unwrap();
            assert_eq!(boundary, "gennie_test_1");
            assert!(body.ends_with(b"--gennie_test_1--\r\n"));
        }
    }
}
