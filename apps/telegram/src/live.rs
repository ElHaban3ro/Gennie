//! Integración del worker de Telegram con el par WebRTC de la Mini App.
use super::*;
use crate::live_relay::Relay;
use reqwest::{Url, blocking::Client};
use serde_json::{Value, json};
use std::{
    io::Read,
    time::{Duration, Instant},
};

const SDP_LIMIT: usize = 128 * 1024;
type Peer<'a> = dyn FnMut(Option<&str>) -> Result<bool> + 'a;
type Connect =
    dyn Fn(&channels::Request, &str, Arc<AtomicBool>, &mut Peer<'_>) -> Result<()> + Send + Sync;
pub(crate) type Invite =
    Box<dyn FnOnce(&api::Destination, &str) -> std::result::Result<(), Error> + Send>;

pub(crate) struct Route {
    pub destination: api::Destination,
    pub bot: i64,
    pub user: i64,
}

pub(crate) struct MenuOffer {
    id: String,
    offer: String,
    init_data: String,
}

pub(crate) struct Integration {
    url: Url,
    transport: Transport,
    connect: Box<Connect>,
    menu_identity: Mutex<crate::live_identity::MenuIdentity>,
}

enum Transport {
    Local(Arc<Relay>),
    Https { secret: String, client: Client },
}

impl Telegram {
    pub fn with_live(
        mut self,
        url: Option<String>,
        secret: Option<String>,
        relay: Option<Arc<Relay>>,
        connect: impl Fn(&channels::Request, &str, Arc<AtomicBool>, &mut Peer<'_>) -> Result<()>
        + Send
        + Sync
        + 'static,
    ) -> Result<Self> {
        let Some(url) = url else {
            return if secret.is_none() {
                Ok(self)
            } else {
                Err("Configura la URL de GPT Live para Telegram".into())
            };
        };
        let mut url = Url::parse(&url).map_err(|_| "URL de GPT Live inválida")?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(
                "Configura una URL HTTPS de GPT Live sin credenciales ni parámetros".into(),
            );
        }
        let transport = if let Some(secret) = secret {
            if url.path() != "/" {
                return Err("Configura el origen HTTPS del servicio separado de GPT Live".into());
            }
            if !(32..=128).contains(&secret.len())
                || !secret
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                return Err(
                    "El secreto del servicio GPT Live debe tener entre 32 y 128 caracteres válidos"
                        .into(),
                );
            }
            let client = Client::builder()
                .https_only(true)
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(4))
                .build()
                .map_err(|_| "No se pudo preparar la señalización de GPT Live")?;
            Transport::Https { secret, client }
        } else {
            if !matches!(url.path(), "/voice" | "/voice/") {
                return Err("Configura la URL HTTPS del dashboard con la ruta /voice".into());
            }
            url.set_path("/voice/");
            Transport::Local(
                relay.ok_or("La voz integrada requiere iniciar el dashboard de Gennie")?,
            )
        };
        let integration = self
            .integration
            .as_mut()
            .ok_or("Configura primero la conversación de Telegram")?;
        Arc::make_mut(integration).live = Some(Arc::new(Integration {
            url,
            transport,
            connect: Box::new(connect),
            menu_identity: Mutex::default(),
        }));
        Ok(self)
    }
}

impl Integration {
    fn post(&self, body: Value) -> Result<Value> {
        let (secret, client) = match &self.transport {
            Transport::Local(relay) => {
                return relay
                    .host(body)
                    .map_err(|_| "Falló la señalización de GPT Live".into());
            }
            Transport::Https { secret, client } => (secret, client),
        };
        let response = client
            .post(self.url.join("/api/host")?)
            .bearer_auth(secret)
            .header("Content-Type", "application/json")
            .body(serde_json::to_vec(&body)?)
            .send()
            .and_then(reqwest::blocking::Response::error_for_status)
            .map_err(|_| "El servicio de señalización no respondió")?;
        let mut bytes = Vec::new();
        response
            .take((SDP_LIMIT * 2 + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| "No se pudo leer la señalización")?;
        if bytes.len() > SDP_LIMIT * 2 {
            return Err("Respuesta de señalización demasiado extensa".into());
        }
        serde_json::from_slice(&bytes).map_err(|_| "Respuesta de señalización inválida".into())
    }

    pub fn poll_menu(&self, bot: i64) -> Result<Option<MenuOffer>> {
        let response = self.post(json!({"action":"menu","bot":bot}))?;
        let Some(id) = response["id"].as_str() else {
            return Ok(None);
        };
        Ok(Some(MenuOffer {
            id: invitation_id(id)?.to_owned(),
            offer: response["offer"]
                .as_str()
                .filter(|offer| valid_sdp(offer))
                .ok_or("Oferta WebRTC inválida")?
                .to_owned(),
            init_data: response["initData"]
                .as_str()
                .filter(|raw| raw.len() <= 16_384)
                .ok_or("Falta la identidad firmada")?
                .to_owned(),
        }))
    }

    pub fn run_menu(&self, store: &Store, bot: i64, menu: MenuOffer, stop: Arc<AtomicBool>) {
        let MenuOffer {
            id,
            offer,
            init_data,
        } = menu;
        let admitted = (|| -> Result<_> {
            let user = self
                .menu_identity
                .lock()
                .map_err(|_| "Identidad de voz no disponible")?
                .consume(&init_data, bot)?;
            Ok((user, store.menu_request(bot, user)?))
        })();
        drop(init_data);
        let Ok((user, request)) = admitted else {
            let _ = self.post(json!({"action":"end","id":id,"denied":true}));
            return;
        };
        let result = self.connect_offer(&request, &id, &offer, stop, || {
            store.menu_profile(bot, user)
        });
        let _ = self.post(json!({"action":"end","id":id,"failed":result.is_err()}));
    }

    pub fn run(
        &self,
        request: &channels::Request,
        invite: Invite,
        route: Route,
        stop: Arc<AtomicBool>,
        approved_profile: impl Fn() -> Result<Option<String>>,
    ) -> std::result::Result<(), String> {
        approved_profile().map_err(|_| "El acceso a GPT Live fue retirado")?;
        let entry = self
            .post(json!({"action":"create","bot":route.bot,"user":route.user}))
            .map_err(|_| "No pude preparar GPT Live. Comprueba el servicio de señalización.")?;
        let id = entry["id"]
            .as_str()
            .and_then(|id| invitation_id(id).ok())
            .ok_or("No pude preparar la invitación de GPT Live.")?;
        let mut url = self.url.clone();
        url.query_pairs_mut().append_pair("session", id);
        if stop.load(Ordering::Acquire) || approved_profile().is_err() {
            let _ = self.post(json!({"action":"end","id":id}));
            return Ok(());
        }
        if let Err(error) = invite(&route.destination, url.as_str()) {
            let _ = self.post(json!({"action":"end","id":id}));
            return Err(if error == Error::Uncertain {
                "Telegram no confirmó la invitación. Envía /live para solicitar otra."
            } else {
                "Telegram rechazó la invitación. Envía /live para solicitar otra."
            }
            .into());
        }
        let result = self.discuss(request, id, stop, approved_profile);
        let _ = self.post(json!({"action":"end","id":id,"failed":result.is_err()}));
        Ok(())
    }

    fn discuss(
        &self,
        request: &channels::Request,
        id: &str,
        stop: Arc<AtomicBool>,
        approved_profile: impl Fn() -> Result<Option<String>>,
    ) -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(180);
        let offer = loop {
            if stop.load(Ordering::Acquire) || Instant::now() >= deadline {
                return Ok(());
            }
            approved_profile()?;
            let reply = self.post(json!({"action":"poll","id":id}))?;
            if reply["closed"] == true {
                return Ok(());
            }
            if let Some(offer) = reply["offer"].as_str() {
                if !valid_sdp(offer) {
                    return Err("Oferta WebRTC inválida".into());
                }
                break offer.to_owned();
            }
            for _ in 0..10 {
                if stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        self.connect_offer(request, id, &offer, stop, approved_profile)
    }

    fn connect_offer(
        &self,
        request: &channels::Request,
        id: &str,
        offer: &str,
        stop: Arc<AtomicBool>,
        approved_profile: impl Fn() -> Result<Option<String>>,
    ) -> Result<()> {
        let still_approved = || -> Result<()> {
            if approved_profile()? != request.profile_id {
                return Err("Cambió el perfil de Telegram. Inicia una nueva sesión Live".into());
            }
            Ok(())
        };
        let mut next_poll = Instant::now();
        still_approved()?;
        (self.connect)(request, offer, stop.clone(), &mut |answer| {
            if let Some(sdp) = answer {
                if !valid_sdp(sdp) {
                    return Err("Respuesta WebRTC inválida".into());
                }
                still_approved()?;
                self.post(json!({"action":"answer","id":id,"sdp":sdp}))?;
            }
            if Instant::now() < next_poll {
                return Ok(false);
            }
            next_poll = Instant::now() + Duration::from_millis(800);
            still_approved()?;
            let reply = self.post(json!({"action":"poll","id":id}))?;
            if reply["closed"] == true {
                stop.store(true, Ordering::Release);
            }
            Ok(reply["connected"] == true)
        })
    }
}

fn invitation_id(id: &str) -> Result<&str> {
    if id.len() == 48 && id.bytes().all(|column| column.is_ascii_hexdigit()) {
        Ok(id)
    } else {
        Err("Identificador de sesión de voz inválido".into())
    }
}

pub(crate) fn valid_sdp(sdp: &str) -> bool {
    sdp.len() <= SDP_LIMIT
        && sdp.starts_with("v=0")
        && sdp.lines().any(|line| line.starts_with("m=audio "))
}
