//! Cliente saliente de Telegram. Los errores de HTTP se traducen sin copiar URL o token.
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
    pub sender_chat: Option<Value>,
    pub business_connection_id: Option<String>,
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
    pub reply_parameters: ReplyParameters,
}
#[derive(Debug, Serialize, PartialEq, Eq)]
pub(crate) struct ReplyParameters {
    pub message_id: i64,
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
    fn identity(&self) -> std::result::Result<Bot, Error>;
    fn updates(&self, offset: Option<i64>) -> std::result::Result<Vec<Update>, Error>;
    fn create_topic(&self, chat_id: i64, name: &str) -> std::result::Result<i64, Error>;
    fn send(&self, destination: &Destination, text: &str) -> std::result::Result<i64, Error>;
}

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

    fn send(&self, destination: &Destination, text: &str) -> std::result::Result<i64, Error> {
        #[derive(Serialize)]
        struct Payload<'a> {
            #[serde(flatten)]
            destination: &'a Destination,
            text: &'a str,
        }
        #[derive(Deserialize)]
        struct Sent {
            message_id: i64,
        }
        self.post::<Sent>("sendMessage", Payload { destination, text })
            .and_then(|sent| {
                (sent.message_id > 0)
                    .then_some(sent.message_id)
                    .ok_or(Error::Uncertain)
            })
    }
}
