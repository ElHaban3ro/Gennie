//! Intercambio SDP en memoria entre la Mini App y el worker de Telegram.
use crate::{
    live::valid_sdp,
    live_identity::{self, MenuIdentity, SignedLaunch, TELEGRAM_KEY},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fmt::Write as _,
    sync::Mutex,
    time::{Duration, Instant},
};

const INVITATION: Duration = Duration::from_secs(180);
const NEGOTIATION: Duration = Duration::from_secs(45);
const CALL: Duration = Duration::from_secs(900);
const MENU_HEARTBEAT: Duration = Duration::from_secs(20);
const PEER_HEARTBEAT: Duration = Duration::from_secs(12);
const PENDING_HOST_HEARTBEAT: Duration = Duration::from_secs(50);
const ACTIVE_HOST_HEARTBEAT: Duration = Duration::from_secs(15);
const PEER_TOKEN_CONTEXT: &[u8] = b"gennie-telegram-voice-peer";

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum PeerAction {
    MenuOffer {
        sdp: String,
        init_data: String,
    },
    Offer {
        id: String,
        sdp: String,
        init_data: String,
    },
    Poll {
        id: String,
        peer_token: String,
        #[serde(default)]
        connected: bool,
    },
    End {
        id: String,
        peer_token: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum RelayError {
    Invalid,
    Unauthorized,
    Forbidden,
    Missing,
    Conflict,
    Unavailable,
}

type Reply = Result<Value, RelayError>;
pub struct Relay {
    state: Mutex<State>,
    telegram_key: [u8; 32],
}

impl Default for Relay {
    fn default() -> Self {
        Self {
            state: Mutex::default(),
            telegram_key: TELEGRAM_KEY,
        }
    }
}

#[derive(Default)]
struct State {
    sessions: HashMap<String, Session>,
    identity: MenuIdentity,
    menu_host: Option<(i64, Instant)>,
}

struct Session {
    bot: i64,
    user: i64,
    menu_proof: Option<String>,
    host_seen: Instant,
    expires: Instant,
    peer: Option<Peer>,
    closed: Option<Closed>,
}

struct Peer {
    key: hmac::Key,
    offer: String,
    answer: Option<String>,
    seen: Instant,
    connected: bool,
}

struct Closed {
    at: Instant,
    failed: bool,
    denied: bool,
    peer_key: Option<hmac::Key>,
}

fn random() -> Result<[u8; 24], RelayError> {
    let mut bytes = [0; 24];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| RelayError::Unavailable)?;
    Ok(bytes)
}

impl Session {
    fn new(bot: i64, user: i64, now: Instant, lifetime: Duration) -> Self {
        Self {
            bot,
            user,
            menu_proof: None,
            host_seen: now,
            expires: now + lifetime,
            peer: None,
            closed: None,
        }
    }

    fn accept_offer(&mut self, offer: String, key: hmac::Key, now: Instant) -> String {
        let token = URL_SAFE_NO_PAD.encode(hmac::sign(&key, PEER_TOKEN_CONTEXT));
        self.peer = Some(Peer {
            key,
            offer,
            answer: None,
            seen: now,
            connected: false,
        });
        token
    }

    fn close(&mut self, now: Instant, failed: bool, denied: bool) {
        self.menu_proof = None;
        self.closed = Some(Closed {
            at: now,
            failed,
            denied,
            peer_key: self.peer.take().map(|peer| peer.key),
        });
    }

    fn expire(&mut self, now: Instant) {
        if self.closed.is_some() {
            return;
        }
        let connected = self.peer.as_ref().is_some_and(|peer| peer.connected);
        let host_timeout = if connected {
            ACTIVE_HOST_HEARTBEAT
        } else {
            PENDING_HOST_HEARTBEAT
        };
        if now >= self.expires
            || now.duration_since(self.host_seen) > host_timeout
            || self
                .peer
                .as_ref()
                .is_some_and(|peer| now.duration_since(peer.seen) > PEER_HEARTBEAT)
        {
            self.close(now, true, false);
        }
    }

    fn authenticate(&self, token: &str) -> Result<(), RelayError> {
        let key = self
            .peer
            .as_ref()
            .map(|peer| &peer.key)
            .or_else(|| {
                self.closed
                    .as_ref()
                    .and_then(|closed| closed.peer_key.as_ref())
            })
            .ok_or(RelayError::Unauthorized)?;
        if token.len() != 43 {
            return Err(RelayError::Unauthorized);
        }
        let token = URL_SAFE_NO_PAD
            .decode(token)
            .map_err(|_| RelayError::Unauthorized)?;
        hmac::verify(key, PEER_TOKEN_CONTEXT, &token).map_err(|_| RelayError::Unauthorized)
    }
}

impl Closed {
    fn reply(&self) -> Value {
        json!({"closed":true,"failed":self.failed,"denied":self.denied})
    }
}

impl State {
    fn cleanup(&mut self, now: Instant) {
        self.sessions.retain(|_, session| {
            session.expire(now);
            session
                .closed
                .as_ref()
                .is_none_or(|closed| now.duration_since(closed.at) <= PEER_HEARTBEAT)
        });
    }

    fn new_id(&self) -> Result<String, RelayError> {
        if self.sessions.len() >= 64 {
            return Err(RelayError::Unavailable);
        }
        let mut id = String::with_capacity(48);
        for byte in random()? {
            write!(id, "{byte:02x}").expect("Escribir en String");
        }
        if self.sessions.contains_key(&id) {
            return Err(RelayError::Unavailable);
        }
        Ok(id)
    }

    fn session(&mut self, id: &str) -> Result<&mut Session, RelayError> {
        self.sessions.get_mut(id).ok_or(RelayError::Missing)
    }
}

impl Relay {
    pub fn cleanup(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.cleanup(Instant::now());
        }
    }

    // El único consumidor HTTP puede operar como par. El worker llama a host en memoria.
    pub fn peer(&self, action: PeerAction) -> Reply {
        let mut state = self.state.lock().map_err(|_| RelayError::Unavailable)?;
        let now = Instant::now();
        state.cleanup(now);
        match action {
            PeerAction::MenuOffer { sdp, init_data } => {
                if !valid_sdp(&sdp) {
                    return Err(RelayError::Invalid);
                }
                let (bot, _) = state
                    .menu_host
                    .filter(|(_, seen)| now.duration_since(*seen) <= MENU_HEARTBEAT)
                    .ok_or(RelayError::Unavailable)?;
                let timestamp = live_identity::now().map_err(|_| RelayError::Unavailable)?;
                let launch =
                    SignedLaunch::verify(&init_data, bot, timestamp, &self.telegram_key, None)
                        .map_err(|_| RelayError::Forbidden)?;
                if state.sessions.values().any(|session| {
                    session.bot == bot && session.user == launch.user && session.peer.is_some()
                }) {
                    return Err(RelayError::Conflict);
                }
                let id = state.new_id()?;
                let key = hmac::Key::new(hmac::HMAC_SHA256, &random()?);
                let user = state
                    .identity
                    .consume_verified(launch, timestamp)
                    .map_err(|_| RelayError::Forbidden)?;
                let mut session = Session::new(bot, user, now, NEGOTIATION);
                let peer_token = session.accept_offer(sdp, key, now);
                session.menu_proof = Some(init_data);
                state.sessions.insert(id.clone(), session);
                Ok(json!({"id":id,"peerToken":peer_token}))
            }
            PeerAction::Offer { id, sdp, init_data } => {
                if !valid_sdp(&sdp) {
                    return Err(RelayError::Invalid);
                }
                let session = state.session(&id)?;
                if session.closed.is_some() || session.peer.is_some() {
                    return Err(RelayError::Forbidden);
                }
                let (bot, user) = (session.bot, session.user);
                let key = hmac::Key::new(hmac::HMAC_SHA256, &random()?);
                let timestamp = live_identity::now().map_err(|_| RelayError::Unavailable)?;
                let launch = SignedLaunch::verify(
                    &init_data,
                    bot,
                    timestamp,
                    &self.telegram_key,
                    Some(user),
                )
                .map_err(|_| RelayError::Forbidden)?;
                state
                    .identity
                    .consume_verified(launch, timestamp)
                    .map_err(|_| RelayError::Forbidden)?;
                let session = state.session(&id)?;
                let peer_token = session.accept_offer(sdp, key, now);
                session.expires = now + NEGOTIATION;
                Ok(json!({"peerToken":peer_token}))
            }
            PeerAction::Poll {
                id,
                peer_token,
                connected,
            } => {
                let session = state.session(&id)?;
                session.authenticate(&peer_token)?;
                if let Some(closed) = &session.closed {
                    return Ok(closed.reply());
                }
                let peer = session.peer.as_mut().ok_or(RelayError::Unauthorized)?;
                peer.seen = now;
                peer.connected |= connected && peer.answer.is_some();
                Ok(json!({"answer":peer.answer}))
            }
            PeerAction::End { id, peer_token } => {
                let session = state.session(&id)?;
                session.authenticate(&peer_token)?;
                if session.closed.is_none() {
                    session.close(now, false, false);
                }
                Ok(json!({}))
            }
        }
    }

    pub(crate) fn host(&self, body: Value) -> Reply {
        let mut state = self.state.lock().map_err(|_| RelayError::Unavailable)?;
        let now = Instant::now();
        state.cleanup(now);
        let action = body["action"].as_str().ok_or(RelayError::Invalid)?;
        if action == "menu" {
            let bot = body["bot"].as_i64().ok_or(RelayError::Invalid)?;
            state.menu_host = Some((bot, now));
            for (id, session) in &mut state.sessions {
                if session.bot == bot
                    && let Some(proof) = session.menu_proof.take()
                {
                    session.host_seen = now;
                    return Ok(
                        json!({"id":id,"offer":session.peer.as_ref().map(|peer| &peer.offer),"initData":proof}),
                    );
                }
            }
            return Ok(json!({}));
        }
        if action == "create" {
            let bot = body["bot"].as_i64().ok_or(RelayError::Invalid)?;
            let user = body["user"].as_i64().ok_or(RelayError::Invalid)?;
            let id = state.new_id()?;
            state
                .sessions
                .insert(id.clone(), Session::new(bot, user, now, INVITATION));
            return Ok(json!({"id":id}));
        }
        let session = state.session(body["id"].as_str().ok_or(RelayError::Invalid)?)?;
        if let Some(closed) = &session.closed {
            return Ok(closed.reply());
        }
        session.host_seen = now;
        match action {
            "poll" => Ok(json!({
                "offer":session.peer.as_ref().map(|peer| &peer.offer),
                "connected":session.peer.as_ref().is_some_and(|peer| peer.connected)
            })),
            "answer" => {
                let sdp = body["sdp"]
                    .as_str()
                    .filter(|sdp| valid_sdp(sdp))
                    .ok_or(RelayError::Invalid)?;
                let peer = session
                    .peer
                    .as_mut()
                    .filter(|peer| peer.answer.is_none())
                    .ok_or(RelayError::Conflict)?;
                peer.answer = Some(sdp.to_owned());
                session.expires = now + CALL;
                Ok(json!({}))
            }
            "end" => {
                session.close(now, body["failed"] == true, body["denied"] == true);
                Ok(json!({}))
            }
            _ => Err(RelayError::Invalid),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::Url;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const SDP: &str = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
    const BOT: i64 = 123;
    const USER: i64 = 456;

    struct Fixture {
        relay: Relay,
        signer: Ed25519KeyPair,
    }

    impl Fixture {
        fn new() -> Self {
            let signer = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
            let relay = Relay {
                telegram_key: signer.public_key().as_ref().try_into().unwrap(),
                ..Relay::default()
            };
            Self { relay, signer }
        }

        fn proof(&self, bot: i64, user: i64, query: Option<&str>, age: u64) -> String {
            let time = (live_identity::now().unwrap() - age).to_string();
            let user = json!({ "id": user }).to_string();
            let mut fields = vec![("auth_date", time.as_str())];
            if let Some(query) = query {
                fields.push(("query_id", query));
            }
            fields.push(("user", &user));
            let mut signed = format!("{bot}:WebAppData");
            for (key, value) in &fields {
                write!(signed, "\n{key}={value}").unwrap();
            }
            let signature = URL_SAFE_NO_PAD.encode(self.signer.sign(signed.as_bytes()));
            let mut url = Url::parse("https://telegram.org/").unwrap();
            url.query_pairs_mut()
                .extend_pairs(fields)
                .append_pair("signature", &signature);
            url.query().unwrap().to_owned()
        }

        fn invite(&self) -> String {
            self.relay
                .host(json!({"action":"create","bot":BOT,"user":USER}))
                .unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    }

    #[test]
    fn invitation_exchanges_sdp_and_requires_the_invited_identity_and_peer_token() {
        let fixture = Fixture::new();
        let relay = &fixture.relay;
        let id = fixture.invite();
        let offer = |id: &str, init_data| {
            relay.peer(PeerAction::Offer {
                id: id.into(),
                sdp: SDP.into(),
                init_data,
            })
        };
        for proof in [
            fixture.proof(BOT, USER + 1, None, 0),
            fixture.proof(BOT + 1, USER, None, 0),
            fixture.proof(BOT, USER, None, 370),
        ] {
            assert_eq!(offer(&id, proof), Err(RelayError::Forbidden));
        }
        let proof = fixture.proof(BOT, USER, None, 0);
        let offered = offer(&id, proof.clone()).unwrap();
        let peer_token = offered["peerToken"].as_str().unwrap().to_owned();
        assert_eq!(offer(&fixture.invite(), proof), Err(RelayError::Forbidden));
        assert_eq!(
            relay.host(json!({"action":"poll","id":id})).unwrap()["offer"],
            SDP
        );
        let poll = |token: &str| {
            relay.peer(PeerAction::Poll {
                id: id.clone(),
                peer_token: token.into(),
                connected: true,
            })
        };
        assert_eq!(poll(&"a".repeat(43)), Err(RelayError::Unauthorized));
        assert_eq!(poll(&peer_token).unwrap()["answer"], Value::Null);
        assert_eq!(
            relay.host(json!({"action":"poll","id":id})).unwrap()["connected"],
            false
        );
        relay
            .host(json!({"action":"answer","id":id,"sdp":SDP}))
            .unwrap();
        assert_eq!(poll(&peer_token).unwrap()["answer"], SDP);
        assert_eq!(
            relay.host(json!({"action":"poll","id":id})).unwrap()["connected"],
            true
        );
        relay
            .peer(PeerAction::End {
                id: id.clone(),
                peer_token: peer_token.clone(),
            })
            .unwrap();
        assert_eq!(
            poll(&peer_token).unwrap(),
            json!({"closed":true,"failed":false,"denied":false})
        );
        assert_eq!(poll(""), Err(RelayError::Unauthorized));
        assert_eq!(
            relay.host(json!({"action":"poll","id":id})).unwrap()["closed"],
            true
        );
    }

    #[test]
    fn menu_hands_off_once_and_reports_denial_and_expiry() {
        let fixture = Fixture::new();
        let relay = &fixture.relay;
        let proof = fixture.proof(BOT, USER, Some("menu"), 0);
        let offer = |init_data| {
            relay.peer(PeerAction::MenuOffer {
                sdp: SDP.into(),
                init_data,
            })
        };
        let menu = || relay.host(json!({"action":"menu","bot":BOT})).unwrap();
        assert_eq!(offer(proof.clone()), Err(RelayError::Unavailable));
        assert_eq!(menu(), json!({}));
        assert_eq!(
            offer(fixture.proof(BOT, USER, None, 0)),
            Err(RelayError::Forbidden)
        );
        let response = offer(proof.clone()).unwrap();
        assert_eq!(
            offer(fixture.proof(BOT, USER, Some("second"), 0)),
            Err(RelayError::Conflict)
        );
        let request = menu();
        assert_eq!(request["id"], response["id"]);
        assert_eq!(request["offer"], SDP);
        assert_eq!(request["initData"], proof);
        assert_eq!(menu(), json!({}));
        relay
            .host(json!({"action":"end","id":response["id"],"denied":true}))
            .unwrap();
        let poll = |response: &Value| {
            // Usa la misma deserialización que el endpoint HTTP.
            relay.peer(
                serde_json::from_value(json!({
                    "action":"poll","id":response["id"],"peerToken":response["peerToken"]
                }))
                .unwrap(),
            )
        };
        assert_eq!(poll(&response).unwrap()["denied"], true);
        assert_eq!(offer(proof), Err(RelayError::Forbidden));

        let response = offer(fixture.proof(BOT, USER, Some("second"), 0)).unwrap();
        let id = response["id"].as_str().unwrap();
        relay
            .state
            .lock()
            .unwrap()
            .sessions
            .get_mut(id)
            .unwrap()
            .expires = Instant::now();
        relay.cleanup();
        assert_eq!(menu(), json!({}));
        assert_eq!(
            poll(&response).unwrap(),
            json!({"closed":true,"failed":true,"denied":false})
        );
        let mut state = relay.state.lock().unwrap();
        let now = Instant::now();
        state.cleanup(now + PEER_HEARTBEAT + Duration::from_secs(1));
        assert!(!state.sessions.contains_key(id));
    }
}
