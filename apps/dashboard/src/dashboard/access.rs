//! Política de acceso web. El origen de la petición se comprueba por separado.
use axum::http::HeaderMap;
use ring::rand::{SecureRandom, SystemRandom};
use std::fmt::Write as _;

#[derive(Clone)]
pub(super) enum Access {
    Local,
    Token(String),
}

impl Access {
    pub(super) fn new(require_token: bool) -> Result<Self, String> {
        if !require_token {
            return Ok(Self::Local);
        }
        let mut entropy = [0; 32];
        SystemRandom::new()
            .fill(&mut entropy)
            .map_err(|_| "No se pudo generar el acceso web local")?;
        let mut token = String::with_capacity(64);
        for byte in entropy {
            write!(token, "{byte:02x}").expect("Escribir en String");
        }
        Ok(Self::Token(token))
    }

    pub(super) fn location(&self, origin: &str) -> String {
        match self {
            Self::Local => format!("{origin}/"),
            Self::Token(token) => format!("{origin}/#access={token}"),
        }
    }

    pub(super) fn authorize(&self, headers: &HeaderMap) -> Result<(), &'static str> {
        match self {
            Self::Local => Ok(()),
            Self::Token(token)
                if headers
                    .get("x-gennie-access")
                    .and_then(|value| value.to_str().ok())
                    == Some(token.as_str()) =>
            {
                Ok(())
            }
            Self::Token(_) => Err("Abre el enlace de acceso que muestra Gennie en la terminal."),
        }
    }

    pub(super) fn prepare_index(&self, html: &'static [u8]) -> axum::body::Body {
        match self {
            Self::Local => axum::body::Body::from(html),
            Self::Token(_) => {
                let html = std::str::from_utf8(html).expect("Vite genera HTML UTF-8");
                axum::body::Body::from(html.replacen(
                    "</head>",
                    "<meta name=\"gennie-access\" content=\"token\"></head>",
                    1,
                ))
            }
        }
    }
}
