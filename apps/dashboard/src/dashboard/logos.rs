//! Logos de presentación. El catálogo y el coordinador no dependen de su disponibilidad.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, Limits};
use regex::Regex;
use reqwest::{
    Client, Url,
    dns::{Name, Resolve, Resolving},
    redirect::Policy,
};
use serde::Deserialize;
use std::{
    io::Cursor,
    net::{IpAddr, SocketAddr},
    sync::{Arc, LazyLock, OnceLock},
    time::Duration,
};

const MAX_RESOURCE_BYTES: usize = 1024 * 1024;
const SIZE: u32 = 144;
const DEADLINE: Duration = Duration::from_secs(5);
static DOWNLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Source {
    Web { url: String },
    Desktop { name: String },
}

pub(super) async fn resolve(source: Source) -> Option<String> {
    let _slot = tokio::time::timeout(DEADLINE, DOWNLOADS.acquire())
        .await
        .ok()?
        .ok()?;
    match source {
        Source::Web { url } => tokio::time::timeout(DEADLINE, website(origin(&url)?))
            .await
            .ok()?,
        Source::Desktop { name } if (1..=200).contains(&name.chars().count()) => {
            tokio::task::spawn_blocking(move || native(&name).and_then(|png| raster(&png)))
                .await
                .ok()?
        }
        Source::Desktop { .. } => None,
    }
}

fn origin(raw: &str) -> Option<Url> {
    if raw.len() > 4096 {
        return None;
    }
    let parsed = Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let origin = Url::parse(&parsed.origin().ascii_serialization()).ok()?;
    permitted_url(&origin).then_some(origin)
}

fn permitted_url(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && matches!(url.port_or_known_default(), Some(80 | 443))
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| {
            host.trim_matches(['[', ']']).parse::<IpAddr>().map_or_else(
                |_| host.contains('.') && !host.trim_end_matches('.').ends_with(".localhost"),
                public_ip,
            )
        })
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !matches!(
                (a, b, c),
                (0 | 10 | 127 | 224..=255, _, _)
                    | (100, 64..=127, _)
                    | (169, 254, _)
                    | (172, 16..=31, _)
                    | (192, 0, 0 | 2)
                    | (192, 88, 99)
                    | (192, 168, _)
                    | (198, 18 | 19, _)
                    | (198, 51, 100)
                    | (203, 0, 113)
            )
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            matches!(a, 0x2000..=0x3fff)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

struct PublicDns;

impl Resolve for PublicDns {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let addresses = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .filter(|address| public_ip(address.ip()))
                .collect::<Vec<SocketAddr>>();
            if addresses.is_empty() {
                return Err("El logo no apunta a una dirección pública".into());
            }
            Ok(Box::new(addresses.into_iter()) as reqwest::dns::Addrs)
        })
    }
}

fn client() -> Option<&'static Client> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .no_proxy()
                .referer(false)
                .dns_resolver(Arc::new(PublicDns))
                .redirect(Policy::custom(|attempt| {
                    if attempt.previous().len() < 2 && permitted_url(attempt.url()) {
                        attempt.follow()
                    } else {
                        attempt.stop()
                    }
                }))
                .timeout(Duration::from_secs(3))
                .user_agent("Gennie")
                .build()
                .ok()
        })
        .as_ref()
}

async fn fetch(url: Url) -> Option<(Url, String, Vec<u8>)> {
    if !permitted_url(&url) {
        return None;
    }
    let mut response = client()?
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|length| length > MAX_RESOURCE_BYTES as u64)
    {
        return None;
    }
    let url = response.url().clone();
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if body.len() + chunk.len() > MAX_RESOURCE_BYTES {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some((url, mime, body))
}

async fn website(origin: Url) -> Option<String> {
    let page = fetch(origin.clone()).await;
    if let Some((base, _, body)) = page
        && let Some(url) = advertised_icon(&String::from_utf8_lossy(&body), &base)
        && let Some(image) = web_image(url).await
    {
        return Some(image);
    }
    web_image(origin.join("/favicon.ico").ok()?).await
}

fn advertised_icon(html: &str, base: &Url) -> Option<Url> {
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<link\b[^>]*>").unwrap());
    static ATTR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)\s(rel|href|sizes)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>]+))"#).unwrap()
    });
    TAG.find_iter(html)
        .filter_map(|tag| {
            let mut rel = "";
            let mut href = "";
            let mut size = 0;
            for attr in ATTR.captures_iter(tag.as_str()) {
                let value = attr
                    .get(2)
                    .or_else(|| attr.get(3))
                    .or_else(|| attr.get(4))?
                    .as_str();
                match attr[1].to_ascii_lowercase().as_str() {
                    "rel" => rel = value,
                    "href" => href = value,
                    "sizes" => {
                        size = value
                            .split_ascii_whitespace()
                            .filter_map(|size| {
                                size.split_once('x')
                                    .and_then(|(wide, _)| wide.parse::<u32>().ok())
                            })
                            .max()
                            .unwrap_or(0)
                    }
                    _ => {}
                }
            }
            let touch = rel
                .split_ascii_whitespace()
                .any(|word| word.eq_ignore_ascii_case("apple-touch-icon"));
            if href.is_empty()
                || !(touch
                    || rel
                        .split_ascii_whitespace()
                        .any(|word| word.eq_ignore_ascii_case("icon")))
            {
                return None;
            }
            let url = base.join(&href.replace("&amp;", "&")).ok()?;
            permitted_url(&url).then_some(((touch, size), url))
        })
        .max_by_key(|(rank, _)| *rank)
        .map(|(_, url)| url)
}

async fn web_image(url: Url) -> Option<String> {
    let (_, mime, bytes) = fetch(url).await?;
    // El SVG solo viaja como data URL para img, nunca se sirve como documento.
    if mime.split(';').next() == Some("image/svg+xml") && (1..=128 * 1024).contains(&bytes.len()) {
        return Some(format!(
            "data:image/svg+xml;base64,{}",
            STANDARD.encode(bytes)
        ));
    }
    tokio::task::spawn_blocking(move || raster(&bytes))
        .await
        .ok()?
}

fn raster(bytes: &[u8]) -> Option<String> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.thumbnail(SIZE, SIZE);
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        STANDARD.encode(png.into_inner())
    ))
}

#[cfg(target_os = "macos")]
fn native(name: &str) -> Option<Vec<u8>> {
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSWorkspace};
    use objc2_foundation::{NSBundle, NSDictionary, NSString};
    use std::{fs, path::PathBuf};

    fn key(value: &str) -> String {
        value
            .to_lowercase()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect()
    }

    fn application_matches(path: &std::path::Path, target: &str) -> bool {
        if path.extension().is_none_or(|extension| extension != "app") {
            return false;
        }
        if path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .is_some_and(|stem| key(stem) == target)
        {
            return true;
        }
        let Some(bundle) = path
            .to_str()
            .and_then(|path| NSBundle::bundleWithPath(&NSString::from_str(path)))
        else {
            return false;
        };
        ["CFBundleDisplayName", "CFBundleName"]
            .into_iter()
            .any(|field| {
                bundle
                    .objectForInfoDictionaryKey(&NSString::from_str(field))
                    .and_then(|name| name.downcast::<NSString>().ok())
                    .is_some_and(|name| key(&name.to_string()) == target)
            })
    }

    objc2::rc::autoreleasepool(|_| {
        let workspace = NSWorkspace::sharedWorkspace();
        let target = key(name);
        if target.is_empty() {
            return None;
        }
        let alias = match target.as_str() {
            "notes" | "notas" | "applenotes" | "notasdeapple" => Some("com.apple.Notes"),
            "reminders" | "recordatorios" | "applereminders" => Some("com.apple.reminders"),
            "safari" => Some("com.apple.Safari"),
            "mail" | "applemail" => Some("com.apple.mail"),
            _ => None,
        };
        let application = alias
            .and_then(|alias| {
                workspace
                    .URLForApplicationWithBundleIdentifier(&NSString::from_str(alias))?
                    .path()
                    .map(|path| PathBuf::from(path.to_string()))
            })
            .or_else(|| {
                [
                    "/Applications",
                    "/System/Applications",
                    "/System/Applications/Utilities",
                ]
                .map(PathBuf::from)
                .into_iter()
                .chain(std::env::home_dir().map(|home| home.join("Applications")))
                .filter_map(|root| fs::read_dir(root).ok())
                .flatten()
                .flatten()
                .map(|file| file.path())
                .find(|path| application_matches(path, &target))
            })?;
        let icon = workspace.iconForFile(&NSString::from_str(application.to_str()?));
        let tiff = icon.TIFFRepresentation()?;
        let bitmap = NSBitmapImageRep::imageRepsWithData(&tiff)
            .to_vec()
            .into_iter()
            .filter_map(|representation| representation.downcast::<NSBitmapImageRep>().ok())
            .filter(|representation| {
                (1..=1024).contains(&representation.pixelsWide())
                    && (1..=1024).contains(&representation.pixelsHigh())
            })
            .max_by_key(|representation| {
                representation.pixelsWide() * representation.pixelsHigh()
            })?;
        // El diccionario vacío no introduce valores de propiedades de tipo incorrecto.
        let png = unsafe {
            bitmap.representationUsingType_properties(
                NSBitmapImageFileType::PNG,
                &NSDictionary::new(),
            )
        }?;
        Some(png.to_vec())
    })
}

#[cfg(not(target_os = "macos"))]
fn native(_name: &str) -> Option<Vec<u8>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_origins_strip_private_url_parts_and_reject_local_resolvers() {
        let base = origin("https://user:password@example.org/private?q=secret#part").unwrap();
        assert_eq!(base.as_str(), "https://example.org/");
        for address in [
            "http://localhost/",
            "https://127.1/",
            "http://192.168.0.1/",
            "http://[::1]/",
            "http://[::ffff:192.168.1.1]/",
            "file:///logo.png",
        ] {
            assert!(origin(address).is_none(), "{address}");
        }
        let html = r#"<link rel="icon" href="http://127.0.0.1/icon"><link rel=icon href=/tiny.png sizes=32x32><link href='/touch.png' rel='apple-touch-icon' sizes='180x180'>"#;
        assert_eq!(
            advertised_icon(html, &base).unwrap().as_str(),
            "https://example.org/touch.png"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn resolves_installed_notes_icon_without_launching_app() {
        let image = native("Notas").expect("Notas viene instalado en macOS");
        assert!(
            raster(&image)
                .unwrap()
                .starts_with("data:image/png;base64,")
        );
    }
}
