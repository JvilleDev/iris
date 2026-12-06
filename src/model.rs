//! Modelo de datos. El JSON es compatible con el `hosts.json` / `layout.json`
//! que escribía la versión Swift (mismos nombres de campo y UUID como texto).

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Brand {
    Dahua,
    Hikvision,
    Reolink,
    Onvif,
    Generic,
}

impl Brand {
    pub const ALL: [Brand; 5] = [Brand::Dahua, Brand::Hikvision, Brand::Reolink, Brand::Onvif, Brand::Generic];

    pub fn label(self) -> &'static str {
        match self {
            Brand::Dahua => "Dahua (RTSP)",
            Brand::Hikvision => "Hikvision (RTSP)",
            Brand::Reolink => "Reolink (RTSP)",
            Brand::Onvif => "ONVIF (genérico)",
            Brand::Generic => "RTSP genérico",
        }
    }

    pub fn supports_channel_scan(self) -> bool {
        matches!(self, Brand::Dahua | Brand::Hikvision | Brand::Reolink)
    }

    pub fn default_port(self) -> &'static str {
        if self == Brand::Onvif { "8000" } else { "554" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    Main,
    Sub,
}

impl Quality {
    fn subtype(self) -> &'static str {
        if self == Quality::Main { "0" } else { "1" }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub id: Uuid,
    pub name: String,
    pub channel_number: u32,
    pub stream: Quality,
    #[serde(default)]
    pub path: String,
    /// Nombre puesto a mano: volver a detectar canales no lo pisa.
    #[serde(default)]
    pub renamed: bool,
}

impl Channel {
    pub fn new(name: impl Into<String>, number: u32) -> Self {
        Self { id: Uuid::new_v4(), name: name.into(), channel_number: number, stream: Quality::Sub, path: String::new(), renamed: false }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Host {
    pub id: Uuid,
    pub name: String,
    pub brand: Brand,
    pub host: String,
    pub port: String,
    pub username: String,
    pub password: String,
    pub channels: Vec<Channel>,
    /// Datos del dispositivo (fabricante, modelo, MAC…); opcional para ser compatible con `hosts.json` antiguo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<crate::deviceinfo::DeviceInfo>,
    /// Conectar por P2P (nube de Dahua) en vez de por `host:port`, usando el número de
    /// serie ya detectado en `info` y las credenciales de siempre. Se puede activar o
    /// desactivar en cualquier momento; no borra ni pide de nuevo nada.
    #[serde(default)]
    pub p2p: bool,
    /// MAC del equipo (`aa:bb:cc:dd:ee:ff`), para buscarlo en la red local en modo híbrido.
    /// Vacía si no se conoce; se rellena al añadir (ONVIF/ISAPI/ARP) o a mano.
    #[serde(default)]
    pub mac: String,
    /// Número de serie, para el fallback P2P en modo híbrido. Vacío si no se conoce;
    /// se rellena al añadir o a mano. Sin él, `hybrid_target` no construye P2P.
    #[serde(default)]
    pub serial: String,
}

impl Host {
    pub fn new(name: impl Into<String>, brand: Brand, host: impl Into<String>, port: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            name: name.into(),
            brand,
            host: host.into(),
            port: port.into(),
            username: String::new(),
            password: String::new(),
            channels: vec![],
            info: None,
            p2p: false,
            mac: String::new(),
            serial: String::new(),
        }
    }

    pub fn rtsp_url(&self, ch: &Channel, quality: Quality) -> String {
        build_rtsp_url(self, ch.channel_number, quality, &ch.path)
    }

    /// Número de serie, si lo hay. Primero el campo `serial`; si no, el detectado en `info`.
    /// Es lo que acepta la conexión P2P; se puede escribir a mano o autodetectar al añadir.
    pub fn known_serial(&self) -> Option<&str> {
        if !self.serial.is_empty() {
            return Some(self.serial.as_str());
        }
        self.info.as_ref().map(|i| i.serial.as_str()).filter(|s| !s.is_empty())
    }

    /// MAC, si la hay. Primero el campo `mac`; si no, la detectada en `info`.
    pub fn known_mac(&self) -> Option<&str> {
        if !self.mac.is_empty() {
            return Some(self.mac.as_str());
        }
        self.info.as_ref().map(|i| i.mac.as_str()).filter(|s| !s.is_empty())
    }

    /// Serie por el que se conecta, si el host va por P2P.
    pub fn via_serial(&self) -> Option<&str> {
        self.p2p.then(|| self.known_serial()).flatten()
    }

    /// Por dónde se llega al equipo, para mostrarlo. Un host dado de alta por serie no tiene IP.
    pub fn address(&self) -> String {
        match self.via_serial() {
            Some(serial) => format!("P2P · {serial}"),
            None => host_port(self),
        }
    }
}

/// Número de serie tal como lo espera la nube: sin espacios ni guiones y en mayúsculas.
pub fn normalize_serial(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace() && *c != '-').collect::<String>().to_ascii_uppercase()
}

/// Target de conexión híbrido: local-primero por MAC→IP, fallback P2P.
/// `local` es una plantilla RTSP con `{IP}` donde irá la IP hallada en la red local;
/// `p2p` es `dahuap2p://…`, o `None` si no hay serial / marca soportada.
#[derive(Clone, Debug, PartialEq)]
pub struct HybridTarget {
    pub mac: String,
    pub serial: String,
    pub local: String,
    pub p2p: Option<String>,
}

/// Placeholder de IP en `HybridTarget::local`.
pub const HYBRID_IP: &str = "{IP}";

/// Construye el target híbrido para un canal a partir del `Host`.
pub fn hybrid_target(h: &Host, channel: u32, q: Quality, path: &str) -> HybridTarget {
    let mac = h.known_mac().map(crate::deviceinfo::normalize_mac).unwrap_or_default();
    let serial = h.known_serial().map(normalize_serial).unwrap_or_default();
    let local = {
        let mut c = h.clone();
        c.p2p = false;
        c.host = HYBRID_IP.to_string();
        build_rtsp_url(&c, channel, q, path)
    };
    // El P2P de Dahua usa rutas Dahua; sin serial o en ONVIF no hay fallback P2P.
    let p2p = if h.p2p && !serial.is_empty() && h.brand != Brand::Onvif {
        let mut c = h.clone();
        c.p2p = true;
        c.brand = Brand::Dahua;
        c.serial = serial.clone();
        c.host.clear();
        Some(build_rtsp_url(&c, channel, q, path))
    } else {
        None
    };
    HybridTarget { mac, serial, local, p2p }
}

/// Codifica como userinfo URL (RFC 3986): todo salvo no reservados.
pub fn pct(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn creds(h: &Host) -> String {
    if h.username.is_empty() { String::new() } else { format!("{}:{}@", pct(&h.username), pct(&h.password)) }
}

pub fn host_port(h: &Host) -> String {
    if h.port.is_empty() { h.host.clone() } else { format!("{}:{}", h.host, h.port) }
}

/// URL RTSP para marcas con ruta conocida. Para `Onvif` devuelve `onvif://…`;
/// se resuelve a RTSP real con `onvif::resolve_stream_uri` antes de reproducir.
/// Si el host tiene P2P activado y serial conocido, la autoridad (`host:port`)
/// se sustituye por `dahuap2p://…@SERIAL`; `p2p::resolve` la resuelve al
/// `rtsp://` real contra el túnel local, igual que se hace con `onvif://`.
pub fn build_rtsp_url(h: &Host, channel: u32, q: Quality, path: &str) -> String {
    let c = creds(h);
    // Camino del dispositivo (todo tras la autoridad); igual con conexión directa o P2P.
    let device_path = match h.brand {
        // Sin `proto=Onvif`: algunos DVR lo validan contra los usuarios ONVIF, aparte, y dan 401.
        Brand::Dahua => format!("/cam/realmonitor?channel={channel}&subtype={}", q.subtype()),
        Brand::Hikvision => format!("/Streaming/Channels/10{channel}{}", if q == Quality::Main { "1" } else { "2" }),
        Brand::Reolink => format!("/h264Preview_{channel:02}_{}", if q == Quality::Main { "main" } else { "sub" }),
        Brand::Onvif => {
            let profile = if q == Quality::Main { "MediaProfile00000" } else { "MediaProfile00001" };
            return format!("onvif://{c}{}?subtype={profile}", host_port(h));
        }
        Brand::Generic => {
            if path.starts_with('/') { path.to_string() } else { format!("/{}", if path.is_empty() { "live" } else { path }) }
        }
    };
    match h.via_serial() {
        Some(serial) => format!("dahuap2p://{c}{}{device_path}", pct(serial)),
        None => format!("rtsp://{c}{}{device_path}", host_port(h)),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayoutKind {
    /// Rejilla NxN (`size`).
    #[default]
    Square,
    /// Una celda grande 2×2 y cinco pequeñas, sobre una base 3×3.
    OnePlusFive,
}

/// Proporción con la que debe verse un frame de `w`×`h`. El HD de algunos DVR Dahua llega con
/// la mitad del ancho (1440×1616, 1280×1440) y es en realidad 16:9.
pub fn display_aspect(w: f32, h: f32) -> f32 {
    let (own, wide) = (w / h, 16.0 / 9.0);
    if (2.0 * own - wide).abs() < 0.03 {
        wide
    } else {
        own
    }
}

/// Cómo se encaja el video en su celda.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FitMode {
    /// Imagen completa y sin deformar; pueden quedar franjas.
    #[default]
    Contain,
    /// Llena la celda recortando lo que sobra.
    Cover,
    /// Llena la celda deformando la imagen.
    Stretch,
}

impl FitMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Contain => "Ajustar",
            Self::Cover => "Llenar",
            Self::Stretch => "Estirar",
        }
    }
    /// Proporción a la que devolver una imagen comprimida antes de buscar personas: al estirar,
    /// la de las celdas.
    pub fn analysis_aspect(self) -> Option<f32> {
        (self == Self::Stretch).then_some(16.0 / 9.0)
    }
    pub fn next(self) -> Self {
        match self {
            Self::Contain => Self::Cover,
            Self::Cover => Self::Stretch,
            Self::Stretch => Self::Contain,
        }
    }
}

/// Rejilla: cada slot guarda el id del canal colocado. `layout.json` antiguo (sin `kind`) es Square.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GridLayout {
    pub size: usize,
    pub slots: Vec<Option<Uuid>>,
    #[serde(default)]
    pub kind: LayoutKind,
    #[serde(default)]
    pub fit: FitMode,
    /// Página visible. `slots` guarda todas las páginas seguidas.
    #[serde(default)]
    pub page: usize,
}

impl GridLayout {
    pub fn empty(size: usize) -> Self {
        Self { size, slots: vec![None; size * size], kind: LayoutKind::Square, fit: FitMode::default(), page: 0 }
    }

    pub fn per_page(&self) -> usize {
        Self::slot_count(self.kind, self.size).max(1)
    }

    pub fn pages(&self) -> usize {
        self.slots.len().div_ceil(self.per_page()).max(1)
    }

    /// Índice en `slots` de la primera celda de la página visible.
    pub fn page_offset(&self) -> usize {
        self.page * self.per_page()
    }

    pub fn page_slots(&self) -> &[Option<Uuid>] {
        self.slots.chunks(self.per_page()).nth(self.page).unwrap_or_default()
    }

    /// Deja `slots` en páginas completas (al menos una) y `page` dentro de rango.
    pub fn normalize(&mut self) {
        let len = self.pages() * self.per_page();
        self.slots.resize(len, None);
        self.page = self.page.min(self.pages() - 1);
    }

    pub fn slot_count(kind: LayoutKind, size: usize) -> usize {
        match kind {
            LayoutKind::Square => size * size,
            LayoutKind::OnePlusFive => 6,
        }
    }
}

/// Una rejilla guardada con nombre: disposición, cámaras de todas las páginas, página y encaje.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedView {
    pub id: Uuid,
    pub name: String,
    pub layout: GridLayout,
}

/// Canal aplanado listo para reproducir.
#[derive(Clone, Debug)]
pub struct ActiveChannel {
    pub id: Uuid,
    pub host_id: Uuid,
    pub channel_number: u32,
    pub quality: Quality,
    pub host_name: String,
    pub host_addr: String,
    pub channel_name: String,
    pub sub_url: String,
    pub main_url: String,
    /// Ruta RTSP propia del canal (vacía = derivada de la marca); para reconstruir híbrido.
    pub path: String,
}

impl ActiveChannel {
    pub fn display_name(&self) -> String {
        format!("{} – {}", self.host_name, self.channel_name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_match_swift_version() {
        let mut h = Host::new("NVR", Brand::Dahua, "10.0.0.5", "554");
        h.username = "admin".into();
        h.password = "p@ss".into();
        let ch = Channel::new("c", 3);
        assert_eq!(h.rtsp_url(&ch, Quality::Sub),
            "rtsp://admin:p%40ss@10.0.0.5:554/cam/realmonitor?channel=3&subtype=1");
        h.brand = Brand::Hikvision;
        assert_eq!(h.rtsp_url(&ch, Quality::Main), "rtsp://admin:p%40ss@10.0.0.5:554/Streaming/Channels/1031");
        h.brand = Brand::Reolink;
        assert_eq!(h.rtsp_url(&ch, Quality::Sub), "rtsp://admin:p%40ss@10.0.0.5:554/h264Preview_03_sub");
    }

    #[test]
    #[test]
    fn hybrid_target_builds_local_template_and_p2p() {
        let mut h = Host::new("NVR", Brand::Dahua, "192.168.1.50", "554");
        h.username = "admin".into();
        h.password = "p@ss".into();
        h.serial = "ab01234-paj00000".into();
        h.mac = "AA-BB-CC-DD-EE-FF".into();
        h.p2p = true; // P2P habilitado: se arma fallback P2P
        let t = hybrid_target(&h, 1, Quality::Sub, "");
        assert_eq!(t.mac, "aa:bb:cc:dd:ee:ff");
        assert_eq!(t.serial, "AB01234PAJ00000");
        // Plantilla local con {IP}, credenciales URL-encoded y puerto conservado.
        assert!(t.local.starts_with("rtsp://admin:p%40ss@{IP}:554/cam/realmonitor?channel=1&subtype=1"), "{}", t.local);
        // P2P: dahuap2p con serial normalizado y marca Dahua.
        assert_eq!(t.p2p.as_deref(), Some("dahuap2p://admin:p%40ss@AB01234PAJ00000/cam/realmonitor?channel=1&subtype=1"), "{:?}", t.p2p);
    }

    #[test]
    fn p2p_url_uses_known_serial_instead_of_host_port() {
        let mut h = Host::new("NVR", Brand::Dahua, "10.0.0.5", "554");
        h.username = "admin".into();
        h.password = "p@ss".into();
        let ch = Channel::new("c", 1);
        // Sin serial detectado todavía, aunque esté activado: se usa la conexión directa.
        h.p2p = true;
        assert!(h.rtsp_url(&ch, Quality::Sub).starts_with("rtsp://admin:p%40ss@10.0.0.5:554/"));

        h.info = Some(crate::deviceinfo::DeviceInfo { serial: "AB01234PAJ00000".into(), ..Default::default() });
        assert_eq!(
            h.rtsp_url(&ch, Quality::Sub),
            "dahuap2p://admin:p%40ss@AB01234PAJ00000/cam/realmonitor?channel=1&subtype=1"
        );
        // Se puede apagar en cualquier momento sin perder ni el serial ni las credenciales.
        h.p2p = false;
        assert!(h.rtsp_url(&ch, Quality::Sub).starts_with("rtsp://admin:p%40ss@10.0.0.5:554/"));
        assert_eq!(h.known_serial(), Some("AB01234PAJ00000"));
    }

    #[test]
    fn parses_swift_json() {
        let j = r#"[{"id":"7E1B1D8E-2A5C-4C3C-9B7B-3F0E6C6F0A11","name":"n","brand":"dahua","host":"h","port":"554",
          "username":"u","password":"p","channels":[{"id":"8E1B1D8E-2A5C-4C3C-9B7B-3F0E6C6F0A11","name":"c","channelNumber":2,"stream":"sub","path":""}]}]"#;
        let v: Vec<Host> = serde_json::from_str(j).unwrap();
        assert_eq!(v[0].channels[0].channel_number, 2);
        let l: GridLayout = serde_json::from_str(r#"{"size":2,"slots":[null,"8E1B1D8E-2A5C-4C3C-9B7B-3F0E6C6F0A11",null,null]}"#).unwrap();
        assert_eq!(l.slots.len(), 4);
        assert_eq!(l.kind, LayoutKind::Square);
    }
}
