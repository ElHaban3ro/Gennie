//! Cliente directo de OpenAI Responses para generación de texto bajo demanda.

use std::{fmt, io::Read, time::Duration};

use reqwest::{
    blocking,
    header::{AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue},
};
use serde::Deserialize;
use serde_json::json;

const ENDPOINT: &str = "https://api.openai.com/v1/responses";
const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;

/// Cliente reutilizable. La generación es bloqueante y debe ejecutarse en un worker.
#[derive(Clone)]
pub struct Client {
    http: blocking::Client,
    endpoint: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct TextResponse {
    pub text: String,
    pub usage: Option<TokenUsage>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub total_tokens: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    MissingKey,
    InvalidKey,
    InvalidRequest,
    ClientSetup,
    Network,
    Timeout,
    HttpStatus(u16),
    ResponseTooLarge,
    InvalidResponse,
    UnfinishedResponse,
    Refused,
    MissingText,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let message = match self {
            Self::MissingKey => "Falta configurar OPENAI_API_KEY",
            Self::InvalidKey => "OPENAI_API_KEY contiene caracteres inválidos",
            Self::InvalidRequest => "OpenAI requiere modelo, texto y un límite de salida positivo",
            Self::ClientSetup => "No se pudo preparar el cliente de OpenAI",
            Self::Network => "No se pudo completar la conexión con OpenAI",
            Self::Timeout => "La consulta a OpenAI agotó el tiempo de espera",
            Self::HttpStatus(status) => {
                return write!(f, "OpenAI rechazó la consulta (HTTP {status})");
            }
            Self::ResponseTooLarge => "La respuesta de OpenAI supera el límite de tamaño",
            Self::InvalidResponse => "La respuesta de OpenAI no es válida",
            Self::UnfinishedResponse => "OpenAI no completó la generación",
            Self::Refused => "OpenAI rechazó generar el texto solicitado",
            Self::MissingText => "OpenAI completó la consulta sin devolver texto",
        };
        f.write_str(message)
    }
}

impl std::error::Error for Error {}

impl Client {
    /// Recibe `Secrets::openai_api_key.as_deref()` desde el punto de composición.
    /// Construir el cliente no envía consultas.
    pub fn new(api_key: Option<&str>) -> Result<Self, Error> {
        Self::with_endpoint(api_key, ENDPOINT)
    }

    fn with_endpoint(api_key: Option<&str>, endpoint: &str) -> Result<Self, Error> {
        let key = api_key
            .map(str::trim)
            .filter(|key| !key.is_empty())
            .ok_or(Error::MissingKey)?;
        let mut authorization =
            HeaderValue::try_from(format!("Bearer {key}")).map_err(|_| Error::InvalidKey)?;
        authorization.set_sensitive(true);
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, authorization);
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        let http = blocking::Client::builder()
            .default_headers(headers)
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(TIMEOUT)
            .build()
            .map_err(|_| Error::ClientSetup)?;
        Ok(Self {
            http,
            endpoint: endpoint.into(),
        })
    }

    /// Genera una respuesta independiente. El límite incluye tokens de razonamiento.
    pub fn generate_text(
        &self,
        model: &str,
        input: &str,
        max_output_tokens: u32,
    ) -> Result<TextResponse, Error> {
        let model = model.trim();
        if model.is_empty() || input.trim().is_empty() || max_output_tokens == 0 {
            return Err(Error::InvalidRequest);
        }
        let body = json!({
            "model": model,
            "input": input,
            "max_output_tokens": max_output_tokens,
            "store": false,
        });
        let response = self
            .http
            .post(self.endpoint.as_str())
            .body(body.to_string())
            .send()
            .map_err(|error| {
                if error.is_timeout() {
                    Error::Timeout
                } else {
                    Error::Network
                }
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(Error::HttpStatus(status.as_u16()));
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_RESPONSE_BYTES)
        {
            return Err(Error::ResponseTooLarge);
        }
        let mut bytes = Vec::new();
        response
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| {
                if error
                    .get_ref()
                    .and_then(|cause| cause.downcast_ref::<reqwest::Error>())
                    .is_some_and(reqwest::Error::is_timeout)
                {
                    Error::Timeout
                } else {
                    Error::Network
                }
            })?;
        if bytes.len() as u64 > MAX_RESPONSE_BYTES {
            return Err(Error::ResponseTooLarge);
        }
        let response: ProviderResponse =
            serde_json::from_slice(&bytes).map_err(|_| Error::InvalidResponse)?;
        response.into_text()
    }
}

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
struct ProviderResponse {
    status: String,
    output: Vec<Output>,
    usage: Option<TokenUsage>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Output {
    Message {
        content: Vec<Content>,
    },
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Content {
    OutputText {
        text: String,
    },
    Refusal,
    #[serde(other)]
    Other,
}

impl ProviderResponse {
    fn into_text(self) -> Result<TextResponse, Error> {
        if self.status != "completed" {
            return Err(Error::UnfinishedResponse);
        }
        let mut text = String::new();
        for item in self.output {
            if let Output::Message { content } = item {
                for part in content {
                    match part {
                        Content::OutputText { text: part } => text.push_str(&part),
                        Content::Refusal => return Err(Error::Refused),
                        Content::Other => (),
                    }
                }
            }
        }
        if text.trim().is_empty() {
            return Err(Error::MissingText);
        }
        Ok(TextResponse {
            text,
            usage: self.usage,
        })
    }
}
