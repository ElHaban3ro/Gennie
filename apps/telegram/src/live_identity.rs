//! Verificación local de la identidad firmada por Telegram, independiente del relay.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use gennie_core::Result;
use reqwest::Url;
use ring::signature::{ED25519, UnparsedPublicKey};
use std::collections::{BTreeMap, HashMap};

pub(crate) const TELEGRAM_KEY: [u8; 32] = [
    0xe7, 0xbf, 0x03, 0xa2, 0xfa, 0x46, 0x02, 0xaf, 0x45, 0x80, 0x70, 0x3d, 0x88, 0xdd, 0xa5, 0xbb,
    0x59, 0xf3, 0x2e, 0xd8, 0xb0, 0x2a, 0x56, 0xc1, 0x87, 0xfe, 0x7d, 0x34, 0xca, 0xed, 0x24, 0x2d,
];

#[derive(Default)]
pub(crate) struct MenuIdentity {
    used: HashMap<[u8; 64], u64>,
}

pub(crate) struct SignedLaunch {
    pub user: i64,
    signature: [u8; 64],
    expires: u64,
}

pub(crate) fn now() -> Result<u64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs())
}

impl MenuIdentity {
    pub fn consume(&mut self, raw: &str, bot: i64) -> Result<i64> {
        self.verify_once(raw, bot, now()?, &TELEGRAM_KEY, None)
    }

    fn verify_once(
        &mut self,
        raw: &str,
        bot: i64,
        now: u64,
        key: &[u8],
        invited: Option<i64>,
    ) -> Result<i64> {
        self.consume_verified(SignedLaunch::verify(raw, bot, now, key, invited)?, now)
    }

    pub fn consume_verified(&mut self, launch: SignedLaunch, now: u64) -> Result<i64> {
        self.used.retain(|_, expires| *expires >= now);
        if self.used.len() >= 4096 || self.used.contains_key(&launch.signature) {
            return Err(
                "La firma de Telegram ya no está disponible para iniciar otra llamada".into(),
            );
        }
        self.used.insert(launch.signature, launch.expires);
        Ok(launch.user)
    }
}

impl SignedLaunch {
    pub fn verify(raw: &str, bot: i64, now: u64, key: &[u8], invited: Option<i64>) -> Result<Self> {
        if raw.len() > 16_384 || raw.contains('#') {
            return Err("Identidad de Telegram inválida".into());
        }
        let url = Url::parse(&format!("https://telegram.org/?{raw}"))
            .map_err(|_| "Identidad de Telegram inválida")?;
        let mut fields = BTreeMap::new();
        for (name, value) in url.query_pairs().into_owned() {
            if fields.insert(name, value).is_some() {
                return Err("Datos de identidad ambiguos".into());
            }
        }
        if invited.is_none()
            && (!fields
                .get("query_id")
                .is_some_and(|id| (1..=512).contains(&id.len()))
                || fields
                    .get("chat_type")
                    .is_some_and(|kind| !matches!(kind.as_str(), "private" | "sender")))
        {
            return Err("Abre el menú desde el chat privado del bot".into());
        }
        fields.remove("hash");
        let signature: [u8; 64] = fields
            .remove("signature")
            .and_then(|sig| URL_SAFE_NO_PAD.decode(sig.trim_end_matches('=')).ok())
            .and_then(|sig| sig.try_into().ok())
            .ok_or("Falta la firma de Telegram")?;
        let issued = fields
            .get("auth_date")
            .and_then(|date| date.parse::<u64>().ok())
            .ok_or("Falta la fecha de Telegram")?;
        if issued > now.saturating_add(30) || now.saturating_sub(issued) > 360 {
            return Err("La identidad de Telegram venció".into());
        }
        let mut signed = format!("{bot}:WebAppData");
        for (name, value) in &fields {
            signed.push('\n');
            signed.push_str(name);
            signed.push('=');
            signed.push_str(value);
        }
        UnparsedPublicKey::new(&ED25519, key)
            .verify(signed.as_bytes(), &signature)
            .map_err(|_| "La firma de Telegram no corresponde al bot")?;
        let user = fields
            .get("user")
            .and_then(|value| serde_json::from_str::<serde_json::Value>(value).ok())
            .and_then(|user| user["id"].as_i64())
            .filter(|user| (1..(1i64 << 52)).contains(user))
            .ok_or("Identidad de usuario inválida")?;
        if invited.is_some_and(|expected| user != expected) {
            return Err("La invitación pertenece a otro usuario de Telegram".into());
        }
        Ok(Self {
            user,
            signature,
            expires: issued.saturating_add(360),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    #[test]
    fn accepts_a_current_signature_from_the_same_bot_once() {
        let key = Ed25519KeyPair::from_seed_unchecked(&[41; 32]).unwrap();
        let proof = |bot, date| {
            let fields = [
                ("auth_date", date),
                ("query_id", "AQfixture"),
                ("user", "{\"id\":456}"),
            ];
            let signed = format!(
                "{bot}:WebAppData\n{}",
                fields
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            );
            let signature = URL_SAFE_NO_PAD.encode(key.sign(signed.as_bytes()).as_ref());
            let mut url = Url::parse("https://telegram.org/").unwrap();
            url.query_pairs_mut()
                .extend_pairs(fields)
                .append_pair("signature", &signature);
            url.query().unwrap().to_owned()
        };
        let mut identity = MenuIdentity::default();
        let signed = proof(123, "1000");
        let public = key.public_key().as_ref();
        assert!(
            identity
                .verify_once(&signed, 124, 1001, public, None)
                .is_err()
        );
        assert!(
            identity
                .verify_once(&signed, 123, 1361, public, None)
                .is_err()
        );
        assert!(
            identity
                .verify_once(&format!("{signed}&user=other"), 123, 1001, public, None)
                .is_err()
        );
        assert_eq!(
            identity
                .verify_once(&signed, 123, 1001, public, None)
                .unwrap(),
            456
        );
        assert!(
            identity
                .verify_once(&signed, 123, 1002, public, Some(456))
                .is_err()
        );
    }
}
