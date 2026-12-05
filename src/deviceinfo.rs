//! Información del dispositivo: fabricante, modelo, firmware, n.º de serie, MAC y tipo (NVR/cámara).
//! Fuentes (en paralelo, la primera que dé el dato gana): ONVIF, API propia del fabricante
//! (Dahua CGI, Hikvision ISAPI) y tabla ARP + OUI para la MAC y el fabricante.

use crate::log::EventLog;
use crate::model::{Brand, Host};
use crate::{discovery, onvif, rtsp};
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceKind {
    Nvr,
    Camera,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    #[serde(default)]
    pub manufacturer: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub firmware: String,
    #[serde(default)]
    pub serial: String,
    #[serde(default)]
    pub mac: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub kind: Option<DeviceKind>,
    /// Fuentes que aportaron datos («ONVIF», «Dahua», «Hikvision», «ARP»).
    #[serde(default)]
    pub sources: Vec<String>,
    /// Avisos de la última consulta (p. ej. credenciales rechazadas).
    #[serde(default)]
    pub notes: Vec<String>,
    /// Puertos de servicio abiertos (80, 554, 37777…).
    #[serde(default)]
    pub ports: Vec<u16>,
    /// Título de la página web del equipo.
    #[serde(default)]
    pub web_title: String,
    /// Cabecera `Server` de la web.
    #[serde(default)]
    pub web_server: String,
}

impl DeviceInfo {
    pub fn is_empty(&self) -> bool {
        self.manufacturer.is_empty()
            && self.model.is_empty()
            && self.firmware.is_empty()
            && self.serial.is_empty()
            && self.mac.is_empty()
            && self.name.is_empty()
            && self.kind.is_none()
            && self.ports.is_empty()
            && self.web_title.is_empty()
    }

    /// Rellena solo los huecos con los datos de `other`.
    pub fn fill_from(&mut self, other: DeviceInfo, source: &str) {
        let mut used = false;
        macro_rules! take {
            ($f:ident) => {
                if self.$f.is_empty() && !other.$f.is_empty() {
                    self.$f = other.$f;
                    used = true;
                }
            };
        }
        take!(manufacturer);
        take!(model);
        take!(firmware);
        take!(serial);
        take!(mac);
        take!(name);
        take!(web_title);
        take!(web_server);
        if self.ports.is_empty() && !other.ports.is_empty() {
            self.ports = other.ports;
            used = true;
        }
        if self.kind.is_none() && other.kind.is_some() {
            self.kind = other.kind;
            used = true;
        }
        if used && !self.sources.iter().any(|s| s == source) {
            self.sources.push(source.to_string());
        }
    }
}

/// GET con autenticación Digest/Basic automática. Devuelve el cuerpo si responde 200.
pub fn http_get(url: &str, user: &str, pass: &str) -> Option<String> {
    http_get_within(url, user, pass, Duration::from_secs(5))
}

pub fn http_get_within(url: &str, user: &str, pass: &str, timeout: Duration) -> Option<String> {
    http_answer(url, user, pass, timeout).filter(|(status, _)| *status == 200).map(|(_, body)| body)
}

/// Como `http_get_within`, pero con el código que sea; `None` solo si no hubo respuesta.
pub fn http_answer(url: &str, user: &str, pass: &str, timeout: Duration) -> Option<(u16, String)> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(timeout)).http_status_as_error(false).build().into();
    let mut resp = agent.get(url).call().ok()?;
    if resp.status().as_u16() == 401 && !user.is_empty() {
        let www = resp.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).map(str::to_string);
        let path = url.splitn(4, '/').nth(3).map(|p| format!("/{p}")).unwrap_or_else(|| "/".into());
        if let Some(auth) = www.and_then(|w| rtsp::auth_header(&w, user, pass, "GET", &path)) {
            resp = agent.get(url).header("Authorization", &auth).call().ok()?;
        }
    }
    let status = resp.status().as_u16();
    Some((status, resp.body_mut().read_to_string().unwrap_or_default()))
}

/// Normaliza una MAC a `aa:bb:cc:dd:ee:ff` (acepta `-`, `:` o sin separadores). Vacío si no es válida.
pub fn normalize_mac(s: &str) -> String {
    let hex: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_lowercase();
    if hex.len() != 12 || hex == "000000000000" || hex == "ffffffffffff" {
        return String::new();
    }
    (0..6).map(|i| &hex[i * 2..i * 2 + 2]).collect::<Vec<_>>().join(":")
}

fn kind_from_text(t: &str) -> Option<DeviceKind> {
    let l = t.to_lowercase();
    if ["nvr", "dvr", "xvr", "recorder", "grabador"].iter().any(|k| l.contains(k)) {
        Some(DeviceKind::Nvr)
    } else if ["ipc", "camera", "cámara", "networkvideotransmitter", "dome", "bullet", "ptz"].iter().any(|k| l.contains(k)) {
        Some(DeviceKind::Camera)
    } else {
        None
    }
}

pub fn http_port(h: &Host) -> String {
    if h.brand == Brand::Onvif && !h.port.is_empty() { h.port.clone() } else { "80".into() }
}

// ---------- ONVIF ----------

pub fn parse_scopes(xml: &str) -> (String, String, Option<DeviceKind>) {
    let (mut name, mut hardware, mut kind) = (String::new(), String::new(), None);
    for (i, _) in xml.match_indices("onvif://www.onvif.org/") {
        let rest = &xml[i + "onvif://www.onvif.org/".len()..];
        let end = rest.find('<').unwrap_or(rest.len());
        let item = rest[..end].trim();
        let dec = rtsp::pct_decode(item);
        if let Some(v) = dec.strip_prefix("name/") {
            name = v.replace('_', " ");
        } else if let Some(v) = dec.strip_prefix("hardware/") {
            hardware = v.to_string();
        } else if let Some(v) = dec.strip_prefix("type/") {
            let k = kind_from_text(v);
            // Recorder gana sobre Transmitter (un NVR también anuncia transmisores).
            if kind != Some(DeviceKind::Nvr) {
                kind = k.or(kind);
            }
        }
    }
    (name, hardware, kind)
}

/// Devuelve lo que ONVIF aporte y, si falló, el motivo. GetScopes suele responder sin login, así que
/// el tipo, el nombre y el hardware salen aunque las credenciales sean incorrectas.
fn onvif_info(h: &Host) -> (Option<DeviceInfo>, Option<String>) {
    let url = format!("http://{}:{}/onvif/device_service", h.host, http_port(h));
    let mut info = DeviceInfo::default();
    let mut note = None;
    match onvif::soap(&url, &h.username, &h.password, "<tds:GetDeviceInformation/>") {
        Ok(body) => {
            info.manufacturer = onvif::tag_text(&body, "Manufacturer").unwrap_or_default();
            info.model = onvif::tag_text(&body, "Model").unwrap_or_default();
            info.firmware = onvif::tag_text(&body, "FirmwareVersion").unwrap_or_default();
            info.serial = onvif::tag_text(&body, "SerialNumber").unwrap_or_default();
            if let Ok(nets) = onvif::soap(&url, &h.username, &h.password, "<tds:GetNetworkInterfaces/>") {
                info.mac = onvif::tag_text(&nets, "HwAddress").map(|m| normalize_mac(&m)).unwrap_or_default();
            }
        }
        Err(e) => {
            note = Some(if e.contains("rechazadas") {
                "ONVIF rechazó el usuario o la contraseña: revísalos (algunos equipos usan un usuario ONVIF distinto al del panel web)".to_string()
            } else {
                format!("ONVIF no respondió: {e}")
            });
        }
    }
    if let Ok(scopes) = onvif::soap(&url, &h.username, &h.password, "<tds:GetScopes/>") {
        let (name, hardware, kind) = parse_scopes(&scopes);
        info.name = name;
        info.kind = kind;
        if info.model.is_empty() {
            info.model = hardware;
        }
    }
    if info.kind.is_none() {
        info.kind = kind_from_text(&info.model);
    }
    ((!info.is_empty()).then_some(info), note)
}

// ---------- Dahua (CGI) ----------

pub fn parse_kv(text: &str) -> std::collections::HashMap<String, String> {
    text.lines()
        .filter_map(|l| l.trim().split_once('='))
        .map(|(k, v)| (k.trim().trim_start_matches("table.").to_string(), v.trim().to_string()))
        .collect()
}

fn dahua_info(h: &Host) -> Option<DeviceInfo> {
    dahua_info_at(h, &format!("{}:{}", h.host, http_port(h)), Duration::from_secs(5))
}

fn dahua_info_at(h: &Host, authority: &str, patience: Duration) -> Option<DeviceInfo> {
    let base = format!("http://{authority}/cgi-bin/magicBox.cgi?action=");
    let http_get = |url: &str, user: &str, pass: &str| http_get_within(url, user, pass, patience);
    let sys = parse_kv(&http_get(&format!("{base}getSystemInfo"), &h.username, &h.password)?);
    let mut info = DeviceInfo { manufacturer: "Dahua".into(), model: sys.get("deviceType").cloned().unwrap_or_default(), serial: sys.get("serialNumber").cloned().unwrap_or_default(), ..Default::default() };
    if info.model.is_empty() && info.serial.is_empty() {
        return None;
    }
    if let Some(v) = http_get(&format!("{base}getSoftwareVersion"), &h.username, &h.password) {
        info.firmware = parse_kv(&v).get("version").map(|v| v.split(',').next().unwrap_or("").to_string()).unwrap_or_default();
    }
    if let Some(v) = http_get(&format!("{base}getMachineName"), &h.username, &h.password) {
        info.name = parse_kv(&v).get("name").cloned().unwrap_or_default();
    }
    info.kind = kind_from_text(&info.model);
    Some(info)
}

// ---------- Hikvision (ISAPI) ----------

pub fn parse_hikvision(xml: &str) -> DeviceInfo {
    let t = |tag: &str| onvif::tag_text(xml, tag).unwrap_or_default();
    DeviceInfo {
        manufacturer: "Hikvision".into(),
        model: t("model"),
        firmware: t("firmwareVersion"),
        serial: t("serialNumber"),
        mac: normalize_mac(&t("macAddress")),
        name: t("deviceName"),
        kind: kind_from_text(&t("deviceType")).or_else(|| kind_from_text(&t("model"))),
        ..Default::default()
    }
}

fn hikvision_info(h: &Host) -> Option<DeviceInfo> {
    let xml = http_get(&format!("http://{}:{}/ISAPI/System/deviceInfo", h.host, http_port(h)), &h.username, &h.password)?;
    let info = parse_hikvision(&xml);
    (!info.model.is_empty() || !info.serial.is_empty()).then_some(info)
}

// ---------- ARP / OUI ----------

fn arp_info(h: &Host) -> Option<DeviceInfo> {
    let ip: Ipv4Addr = h.host.parse().ok()?;
    if ip.is_loopback() {
        return None;
    }
    // Una conexión TCP corta fuerza la entrada ARP antes de leer la tabla.
    for port in [80u16, 554, 443] {
        if TcpStream::connect_timeout(&SocketAddr::from((ip, port)), Duration::from_millis(500)).is_ok() {
            break;
        }
    }
    let mac = discovery::arp_table().get(&ip.to_string()).cloned()?;
    let (_, vendor) = discovery::vendor_from_mac(&mac);
    Some(DeviceInfo { mac, manufacturer: vendor.to_string(), ..Default::default() })
}

// ---------- Huella de red (sin credenciales) ----------

/// Extrae el contenido de `<title>…</title>` (insensible a mayúsculas), recortado y en una línea.
pub fn html_title(html: &str) -> String {
    let lower = html.to_lowercase();
    let Some(s) = lower.find("<title") else { return String::new() };
    let Some(gt) = lower[s..].find('>') else { return String::new() };
    let start = s + gt + 1;
    let Some(end) = lower[start..].find("</title>") else { return String::new() };
    html[start..start + end].split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Deduce fabricante y tipo a partir de puertos abiertos y de los textos de la web. Devuelve
/// `(fabricante, es_probable)`: si solo hay indicios por puerto, el fabricante va marcado «(probable)».
pub fn classify(ports: &[u16], title: &str, server: &str, realm: &str) -> (String, Option<DeviceKind>) {
    let text = format!("{title} {server} {realm}").to_lowercase();
    let mut kind = kind_from_text(&text);
    let named = [("dahua", "Dahua"), ("hikvision", "Hikvision"), ("reolink", "Reolink"), ("uniview", "Uniview"), ("axis", "Axis"), ("hanwha", "Hanwha"), ("amcrest", "Amcrest"), ("imou", "Imou"), ("tp-link", "TP-Link"), ("tapo", "TP-Link Tapo"), ("ezviz", "Ezviz")];
    let mut maker = named.iter().find(|(k, _)| text.contains(k)).map(|(_, n)| n.to_string()).unwrap_or_default();
    if maker.is_empty() && (realm.to_lowercase().starts_with("login to") || ports.contains(&37777)) {
        maker = if ports.contains(&37777) { "Dahua".into() } else { "Dahua / Imou / Amcrest (probable)".into() };
    }
    if maker.is_empty() && text.contains("ds-") {
        maker = "Hikvision".into();
    }
    if maker.is_empty() && ports.contains(&8000) && ports.contains(&554) {
        maker = "Hikvision (probable)".into();
    }
    if ports.contains(&34567) {
        // Puerto de los DVR «XMEye» y similares (genéricos chinos).
        if maker.is_empty() {
            maker = "DVR genérico XMEye (probable)".into();
        }
        kind = kind.or(Some(DeviceKind::Nvr));
    }
    (maker, kind)
}

fn fingerprint(h: &Host) -> Option<DeviceInfo> {
    let ip: Ipv4Addr = h.host.parse().ok()?;
    if ip.is_loopback() {
        return None;
    }
    const PORTS: [u16; 10] = [80, 443, 554, 8000, 8080, 8554, 8899, 9000, 34567, 37777];
    let ports: Vec<u16> = std::thread::scope(|s| {
        let hs: Vec<_> = PORTS.iter().map(|&p| s.spawn(move || TcpStream::connect_timeout(&SocketAddr::from((ip, p)), Duration::from_millis(500)).is_ok().then_some(p))).collect();
        hs.into_iter().filter_map(|j| j.join().ok().flatten()).collect()
    });
    if ports.is_empty() {
        return None;
    }
    let mut info = DeviceInfo { ports: ports.clone(), ..Default::default() };
    let web_port = if ports.contains(&80) { Some(80) } else if ports.contains(&8080) { Some(8080) } else { None };
    let mut realm = String::new();
    if let Some(p) = web_port {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(3))).http_status_as_error(false).build().into();
        if let Ok(mut resp) = agent.get(&format!("http://{ip}:{p}/")).call() {
            info.web_server = resp.headers().get("server").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            realm = resp.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).and_then(|v| v.split("realm=\"").nth(1)).and_then(|v| v.split('"').next()).unwrap_or("").to_string();
            if let Ok(body) = resp.body_mut().with_config().limit(16 * 1024).read_to_string() {
                info.web_title = html_title(&body);
            }
        }
    }
    let (maker, kind) = classify(&ports, &info.web_title, &info.web_server, &realm);
    info.manufacturer = maker;
    info.kind = kind;
    Some(info)
}

/// Consulta todas las fuentes en paralelo y las fusiona (ONVIF > fabricante > ARP > huella de red).
/// Por P2P solo hay la API web de Dahua, a través del túnel. Si falla, devuelve el motivo en
/// `notes` y nada más; si responde, `sources` lleva «P2P».
fn fetch_over_p2p(h: &Host, serial: &str, log: &EventLog) -> DeviceInfo {
    let mut info = DeviceInfo::default();
    let found = crate::recordings::web_authority(h, log).and_then(|addr| dahua_info_at(h, &addr, Duration::from_secs(15)).ok_or_else(|| "el equipo no respondió a la consulta: revisa usuario y contraseña".to_string()));
    match found {
        Ok(i) => {
            info.fill_from(i, "P2P");
            // El serie con el que se llegó es el bueno para volver a conectar.
            info.serial = serial.to_string();
        }
        Err(e) => info.notes.push(format!("P2P: {e}")),
    }
    info
}

pub fn fetch(h: &Host, log: &EventLog) -> DeviceInfo {
    if let Some(serial) = h.via_serial() {
        return fetch_over_p2p(h, serial, log);
    }
    let finger = std::thread::scope(|s| {
        let f = s.spawn(|| fingerprint(h));
        let rest = fetch_authenticated(h);
        (f.join().ok().flatten(), rest)
    });
    let (finger, mut info) = finger;
    if let Some(f) = finger {
        info.fill_from(f, "Red");
    }
    info
}

fn fetch_authenticated(h: &Host) -> DeviceInfo {
    let (onvif_r, vendor_r, arp_r) = std::thread::scope(|s| {
        let a = s.spawn(|| onvif_info(h));
        let b = s.spawn(|| match h.brand {
            Brand::Dahua => dahua_info(h).map(|i| (i, "Dahua")),
            Brand::Hikvision => hikvision_info(h).map(|i| (i, "Hikvision")),
            Brand::Reolink => None,
            // Marca desconocida: se prueban ambas APIs.
            Brand::Onvif | Brand::Generic => dahua_info(h).map(|i| (i, "Dahua")).or_else(|| hikvision_info(h).map(|i| (i, "Hikvision"))),
        });
        let c = s.spawn(|| arp_info(h));
        (a.join().unwrap_or((None, None)), b.join().ok().flatten(), c.join().ok().flatten())
    });
    let (onvif_data, onvif_note) = onvif_r;
    let mut info = DeviceInfo::default();
    let had_vendor = vendor_r.is_some();
    if let Some(i) = onvif_data {
        info.fill_from(i, "ONVIF");
    }
    if let Some((i, src)) = vendor_r {
        info.fill_from(i, src);
    }
    if let Some(i) = arp_r {
        info.fill_from(i, "ARP");
    }
    // El aviso solo importa si ninguna fuente identificó el equipo (modelo/serie).
    if info.model.is_empty() && info.serial.is_empty() && !had_vendor {
        info.notes.extend(onvif_note);
    }
    info
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_heuristics() {
        assert_eq!(html_title("<html><HEAD><title>\n  Web  Service \n</title></head>"), "Web Service");
        assert_eq!(html_title("sin titulo"), "");
        let (m, k) = classify(&[80, 554, 37777], "", "", "");
        assert_eq!((m.as_str(), k), ("Dahua", None));
        let (m, k) = classify(&[80, 554], "DVR Login", "", "Login to 3075FF0B");
        assert_eq!((m.as_str(), k), ("Dahua / Imou / Amcrest (probable)", Some(DeviceKind::Nvr)));
        let (m, k) = classify(&[80, 34567], "", "", "");
        assert_eq!((m.as_str(), k), ("DVR genérico XMEye (probable)", Some(DeviceKind::Nvr)));
        assert_eq!(classify(&[80], "", "Hikvision-Webs", "").0, "Hikvision");
    }

    #[test]
    fn macs_normalize() {
        assert_eq!(normalize_mac("3C-E3-6B-56-D0-90"), "3c:e3:6b:56:d0:90");
        assert_eq!(normalize_mac("3ce36b56d090"), "3c:e3:6b:56:d0:90");
        assert_eq!(normalize_mac("00:00:00:00:00:00"), "");
        assert_eq!(normalize_mac("xyz"), "");
    }

    #[test]
    fn scopes_name_hardware_kind() {
        let x = "<s>onvif://www.onvif.org/type/NetworkVideoTransmitter</s><s>onvif://www.onvif.org/name/DH-IPC_HFW2431</s><s>onvif://www.onvif.org/hardware/IPC-HFW2431S</s>";
        let (n, hw, k) = parse_scopes(x);
        assert_eq!((n.as_str(), hw.as_str(), k), ("DH-IPC HFW2431", "IPC-HFW2431S", Some(DeviceKind::Camera)));
        let nvr = "<s>onvif://www.onvif.org/type/NetworkVideoTransmitter</s><s>onvif://www.onvif.org/type/NetworkVideoRecorder</s>";
        assert_eq!(parse_scopes(nvr).2, Some(DeviceKind::Nvr));
    }

    #[test]
    fn vendor_formats() {
        let kv = parse_kv("deviceType=DH-NVR4108HS-8P\r\nserialNumber=6G0123ABC\r\n");
        assert_eq!(kv["deviceType"], "DH-NVR4108HS-8P");
        assert_eq!(kind_from_text(&kv["deviceType"]), Some(DeviceKind::Nvr));
        let hik = parse_hikvision("<DeviceInfo><deviceName>Puerta</deviceName><model>DS-2CD2143G0-I</model><serialNumber>DS-2CD2143G0-I2020</serialNumber><macAddress>3c:e3:6b:56:d0:90</macAddress><firmwareVersion>V5.5.82</firmwareVersion><deviceType>IPCamera</deviceType></DeviceInfo>");
        assert_eq!((hik.model.as_str(), hik.mac.as_str(), hik.kind), ("DS-2CD2143G0-I", "3c:e3:6b:56:d0:90", Some(DeviceKind::Camera)));
    }

    #[test]
    fn merge_fills_only_gaps() {
        let mut a = DeviceInfo { model: "A".into(), ..Default::default() };
        a.fill_from(DeviceInfo { model: "B".into(), mac: "aa:bb:cc:dd:ee:ff".into(), ..Default::default() }, "ARP");
        assert_eq!((a.model.as_str(), a.mac.as_str()), ("A", "aa:bb:cc:dd:ee:ff"));
        assert_eq!(a.sources, vec!["ARP"]);
    }
}
