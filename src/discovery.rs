//! Descubrimiento de dispositivos (ONVIF WS-Discovery + escaneo de subred) y de canales.

use crate::log::EventLog;
use crate::model::*;
use crate::{rtsp, onvif};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    Nvr,
    Camera,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Nvr => "NVR / Grabador",
            Category::Camera => "Cámara IP",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Discovered {
    pub ip: String,
    pub name: String,
    pub brand: Brand,
    pub port: String,
    pub category: Category,
    pub extra: String,
    /// Huella sin credenciales (puertos, web, MAC, tipo probable); `None` mientras se consulta.
    pub info: Option<crate::deviceinfo::DeviceInfo>,
}

pub enum Msg {
    Found(Discovered),
    /// Información ampliada de un dispositivo ya listado (por IP).
    Info(String, crate::deviceinfo::DeviceInfo),
    Done,
}

/// Consulta en segundo plano la huella de un dispositivo encontrado, para saber si es NVR/DVR o cámara
/// antes de añadirlo.
fn spawn_probe(d: &Discovered, tx: mpsc::Sender<Msg>, ctx: eframe::egui::Context) {
    let host = Host::new(d.name.clone(), d.brand, d.ip.clone(), d.port.clone());
    let ip = d.ip.clone();
    std::thread::spawn(move || {
        let info = crate::deviceinfo::fetch(&host, &EventLog::default());
        let _ = tx.send(Msg::Info(ip, info));
        ctx.request_repaint();
    });
}

/// Lanza la búsqueda en segundo plano; los resultados llegan por el canal.
pub fn start(ctx: eframe::egui::Context) -> mpsc::Receiver<Msg> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let (tx1, tx2) = (tx.clone(), tx.clone());
        let (c1, c2) = (ctx.clone(), ctx.clone());
        // Un mismo equipo puede aparecer por WS-Discovery y por el escaneo: solo se consulta una vez.
        let seen = std::sync::Arc::new(std::sync::Mutex::new(std::collections::HashSet::<String>::new()));
        let (seen1, seen2) = (seen.clone(), seen);
        let a = std::thread::spawn(move || ws_discovery(|d| {
            if seen1.lock().unwrap().insert(d.ip.clone()) {
                spawn_probe(&d, tx1.clone(), c1.clone());
            }
            let _ = tx1.send(Msg::Found(d));
            c1.request_repaint();
        }));
        let b = std::thread::spawn(move || scan_subnet(|d| {
            if seen2.lock().unwrap().insert(d.ip.clone()) {
                spawn_probe(&d, tx2.clone(), c2.clone());
            }
            let _ = tx2.send(Msg::Found(d));
            c2.request_repaint();
        }));
        let _ = a.join();
        let _ = b.join();
        let _ = tx.send(Msg::Done);
        ctx.request_repaint();
    });
    rx
}

// ---------- ONVIF WS-Discovery (UDP multicast 239.255.255.250:3702) ----------

fn ws_discovery(on_found: impl Fn(Discovered)) {
    let probe = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><e:Envelope xmlns:e="http://www.w3.org/2003/05/soap-envelope" xmlns:w="http://schemas.xmlsoap.org/ws/2004/08/addressing" xmlns:d="http://schemas.xmlsoap.org/ws/2005/04/discovery" xmlns:dn="http://www.onvif.org/ver10/network/wsdl"><e:Header><w:MessageID>uuid:{}</w:MessageID><w:To>urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To><w:Action>http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action></e:Header><e:Body><d:Probe><d:Types>dn:NetworkVideoTransmitter</d:Types></d:Probe></e:Body></e:Envelope>"#,
        uuid::Uuid::new_v4()
    );
    let Ok(sock) = UdpSocket::bind("0.0.0.0:0") else { return };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(300)));
    let _ = sock.send_to(probe.as_bytes(), "239.255.255.250:3702");
    let end = Instant::now() + Duration::from_millis(2500);
    let mut buf = vec![0u8; 65535];
    while Instant::now() < end {
        if let Ok((n, _)) = sock.recv_from(&mut buf) {
            if let Some(d) = parse_probe_match(&String::from_utf8_lossy(&buf[..n])) {
                on_found(d);
            }
        }
    }
}

pub fn parse_probe_match(xml: &str) -> Option<Discovered> {
    let xaddrs = onvif::tag_text(xml, "XAddrs")?;
    let first = xaddrs.split_whitespace().next()?;
    let rest = first.strip_prefix("http://").or_else(|| first.strip_prefix("https://"))?;
    let authority = rest.split('/').next()?;
    let (ip, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.contains(']') => (h.to_string(), p.to_string()),
        _ => (authority.to_string(), "80".to_string()),
    };
    let lower = xml.to_lowercase();
    let brand = if lower.contains("dahua") {
        Brand::Dahua
    } else if lower.contains("hikvision") {
        Brand::Hikvision
    } else if lower.contains("reolink") {
        Brand::Reolink
    } else {
        Brand::Onvif
    };
    // El puerto de XAddrs es el de ONVIF/HTTP; las marcas con RTSP propio usan 554.
    let port = if brand == Brand::Onvif { port } else { "554".to_string() };
    let is_nvr = ["networkvideorecorder", "receiver", "recorder", "dvr", "nvr"].iter().any(|k| lower.contains(k));
    let category = if is_nvr { Category::Nvr } else { Category::Camera };
    let name = if matches!(brand, Brand::Onvif | Brand::Generic) {
        format!("{} en {ip}", category.label())
    } else {
        format!("{} ({})", brand.label(), category.label())
    };
    Some(Discovered { ip, name, brand, port, category, extra: format!("ONVIF WS-Discovery · {}", category.label()), info: None })
}

// ---------- Escaneo de subred /24 (puerto RTSP 554) ----------

fn local_ipv4() -> Option<Ipv4Addr> {
    // "Conectar" UDP no envía paquetes; solo fija la interfaz de salida.
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?;
    match s.local_addr().ok()?.ip() {
        IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() => Some(v4),
        _ => None,
    }
}

fn port_open(ip: Ipv4Addr, port: u16, timeout_ms: u64) -> bool {
    TcpStream::connect_timeout(&SocketAddr::from((ip, port)), Duration::from_millis(timeout_ms)).is_ok()
}

fn scan_subnet(on_found: impl Fn(Discovered) + Sync) {
    let Some(local) = local_ipv4() else { return };
    let [a, b, c, _] = local.octets();
    let arp = arp_table();
    let next = AtomicUsize::new(1);
    std::thread::scope(|scope| {
        for _ in 0..48 {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i > 254 {
                    break;
                }
                let ip = Ipv4Addr::new(a, b, c, i as u8);
                if ip == local || !port_open(ip, 554, 400) {
                    continue;
                }
                let mac = arp.get(&ip.to_string()).cloned().unwrap_or_default();
                let (brand, vendor) = vendor_from_mac(&mac);
                let is_nvr = match brand {
                    Brand::Dahua => port_open(ip, 37777, 300),
                    Brand::Hikvision => port_open(ip, 8000, 300),
                    _ => false,
                };
                let category = if is_nvr { Category::Nvr } else { Category::Camera };
                let name = if vendor.is_empty() {
                    format!("{} en {ip}", category.label())
                } else {
                    format!("{vendor} ({}) en {ip}", category.label())
                };
                let extra = if mac.is_empty() {
                    format!("Puerto RTSP 554 · {}", category.label())
                } else if vendor.is_empty() {
                    format!("MAC: {mac} · {}", category.label())
                } else {
                    format!("MAC: {mac} ({vendor}) · {}", category.label())
                };
                on_found(Discovered { ip: ip.to_string(), name, brand, port: "554".into(), category, extra, info: None });
            });
        }
    });
}

/// `arp -a` → ip → mac, normalizado a `aa:bb:cc:dd:ee:ff` (macOS omite ceros a la izquierda).
pub fn arp_table() -> HashMap<String, String> {
    let mut cmd = Command::new("arp");
    cmd.arg("-a");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else { return HashMap::new() };
    parse_arp(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_arp(text: &str) -> HashMap<String, String> {
    let mut t = HashMap::new();
    for line in text.lines() {
        let (ip, mac) = if let (Some(l), Some(r)) = (line.find('('), line.find(')')) {
            // macOS/Linux: ? (192.168.1.50) at 3c:e3:6b:56:d0:90 on en0 ifscope [ethernet]
            let Some(mac) = line[r..].split(" at ").nth(1).and_then(|s| s.split_whitespace().next()) else { continue };
            (line[l + 1..r].to_string(), mac.to_string())
        } else {
            // Windows:   192.168.1.1          3c-e3-6b-56-d0-90     dynamic
            let mut it = line.split_whitespace();
            match (it.next(), it.next()) {
                (Some(ip), Some(mac)) if ip.parse::<Ipv4Addr>().is_ok() => (ip.to_string(), mac.to_string()),
                _ => continue,
            }
        };
        let norm: Vec<String> = mac.split(|c| c == ':' || c == '-').map(|o| format!("{:0>2}", o.to_lowercase())).collect();
        if norm.len() == 6 && norm.iter().all(|o| o.len() == 2 && o.chars().all(|c| c.is_ascii_hexdigit())) && norm.join("") != "ffffffffffff" {
            t.insert(ip, norm.join(":"));
        }
    }
    t
}

pub fn vendor_from_mac(mac: &str) -> (Brand, &'static str) {
    let clean: String = mac.chars().filter(|c| c.is_ascii_hexdigit()).collect::<String>().to_lowercase();
    if clean.len() < 6 {
        return (Brand::Generic, "");
    }
    match &clean[..6] {
        "30ddaa" | "bc325b" | "4c11bf" | "a41437" | "d45383" | "e42019" | "f4e4ad" | "001a15" | "001212" => (Brand::Dahua, "Dahua"),
        "3ce36b" | "bcad28" | "e02efe" | "10521c" | "4419b6" | "803f5d" | "ac220b" | "b4a382" | "c056e3" => (Brand::Hikvision, "Hikvision"),
        "ec71db" | "102c6b" | "9c8e99" | "ec71d0" => (Brand::Reolink, "Reolink"),
        "000918" | "00166c" | "0024e9" | "700940" => (Brand::Generic, "Hanwha/Samsung"),
        "00408c" | "ac13df" | "b8a44f" | "0002d1" => (Brand::Generic, "Axis"),
        "6c2056" | "38ad8a" => (Brand::Generic, "Uniview"),
        _ => (Brand::Generic, ""),
    }
}

// ---------- Canales de un host ----------

/// Títulos de canal Dahua vía CGI (`configManager.cgi?action=getConfig&name=ChannelTitle`).
fn dahua_titles(h: &Host, authority: &str, patience: Duration) -> Option<Vec<Channel>> {
    let url = format!("http://{authority}/cgi-bin/configManager.cgi?action=getConfig&name=ChannelTitle");
    let text = crate::deviceinfo::http_get_within(&url, &h.username, &h.password, patience)?;
    let chans = parse_dahua_titles(&text);
    (!chans.is_empty()).then_some(chans)
}

pub fn parse_dahua_titles(text: &str) -> Vec<Channel> {
    // table.ChannelTitle[0].Name=pared beltran
    let mut out = vec![];
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("table.ChannelTitle[") else { continue };
        let Some((idx, name)) = rest.split_once("].Name=") else { continue };
        if let (Ok(i), name) = (idx.parse::<u32>(), name.trim()) {
            if !name.is_empty() {
                out.push(Channel::new(name, i + 1));
            }
        }
    }
    out
}

/// Detecta los canales del host: títulos Dahua, o sondeo RTSP 1..=16 en paralelo.
pub fn discover_channels(h: &Host, log: &EventLog) -> Vec<Channel> {
    log.info(format!("Iniciando autodescubrimiento de canales para {} ({})…", h.name, h.address()));
    if h.via_serial().is_some() {
        return discover_over_p2p(h, log);
    }
    let mut found = if h.brand == Brand::Dahua { dahua_titles(h, &h.host, Duration::from_secs(5)).unwrap_or_default() } else { vec![] };

    if found.is_empty() {
        let max = if h.brand.supports_channel_scan() { 16 } else { 1 };
        let results: Vec<Option<u32>> = std::thread::scope(|s| {
            let handles: Vec<_> = (1..=max)
                .map(|c| {
                    s.spawn(move || {
                        let mut url = build_rtsp_url(h, c, Quality::Sub, "");
                        if url.starts_with("onvif://") {
                            url = onvif::resolve_rtsp(&url).ok()?;
                        }
                        rtsp::probe(&url).then_some(c)
                    })
                })
                .collect();
            handles.into_iter().map(|j| j.join().ok().flatten()).collect()
        });
        found = results.into_iter().flatten().map(|c| Channel::new(format!("Canal {c}"), c)).collect();
    }
    found.sort_by_key(|c| c.channel_number);
    if found.is_empty() {
        // Un NVR puede tener hasta 16 canales; una cámara suelta o un dispositivo ONVIF/RTSP genérico, uno.
        let n = if h.brand.supports_channel_scan() { 16 } else { 1 };
        log.warn(format!("No se obtuvieron canales en {}. Se {} {n} por defecto.", h.name, if n == 1 { "crea" } else { "crean" }));
        found = (1..=n).map(|c| Channel::new(format!("Canal {c}"), c)).collect();
    } else {
        log.info(format!("Se autodescubrieron {} canales en {}.", found.len(), h.name));
    }
    found
}

/// Canales por el túnel: una sola consulta de títulos (sondear 16 por RTSP lo saturaría). Si
/// falla, se conservan los que hubiera; en un alta nueva se crean 16.
fn discover_over_p2p(h: &Host, log: &EventLog) -> Vec<Channel> {
    let titles = crate::recordings::web_authority(h, log).and_then(|addr| dahua_titles(h, &addr, Duration::from_secs(15)).ok_or_else(|| "el equipo no entregó la lista (revisa usuario y contraseña)".to_string()));
    match titles {
        Ok(found) => {
            log.info(format!("Se autodescubrieron {} canales en {}.", found.len(), h.name));
            found
        }
        Err(e) => {
            log.error(format!("{}: sin canales por P2P: {e}", h.name));
            if !h.channels.is_empty() {
                return h.channels.clone();
            }
            (1..=16).map(|c| Channel::new(format!("Canal {c}"), c)).collect()
        }
    }
}

pub fn sort_by_ip(v: &mut [Discovered]) {
    let key = |s: &str| s.parse::<Ipv4Addr>().map(u32::from).unwrap_or(u32::MAX);
    v.sort_by_key(|d| key(&d.ip));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_probe_match() {
        let xml = r#"<d:ProbeMatch><d:Types>dn:NetworkVideoTransmitter</d:Types><d:Scopes>onvif://www.onvif.org/hardware/Dahua</d:Scopes><d:XAddrs>http://192.168.1.50:80/onvif/device_service http://[fe80::1]/x</d:XAddrs></d:ProbeMatch>"#;
        let d = parse_probe_match(xml).unwrap();
        assert_eq!((d.ip.as_str(), d.port.as_str(), d.brand, d.category), ("192.168.1.50", "554", Brand::Dahua, Category::Camera));
    }

    #[test]
    fn parses_arp_unix_and_windows() {
        let t = parse_arp("? (192.168.1.50) at 3c:e3:6b:6:d0:90 on en0 ifscope [ethernet]\n? (192.168.1.9) at (incomplete) on en0\n");
        assert_eq!(t["192.168.1.50"], "3c:e3:6b:06:d0:90");
        assert!(!t.contains_key("192.168.1.9"));
        let w = parse_arp("Interface: 192.168.1.2 --- 0x4\n  Internet Address      Physical Address      Type\n  192.168.1.1           3c-e3-6b-56-d0-90     dynamic\n  192.168.1.255         ff-ff-ff-ff-ff-ff     static\n");
        assert_eq!(w["192.168.1.1"], "3c:e3:6b:56:d0:90");
        assert!(!w.contains_key("192.168.1.255"));
    }

    #[test]
    fn dahua_titles_and_vendor() {
        let c = parse_dahua_titles("table.ChannelTitle[0].Name=pared beltran\r\ntable.ChannelTitle[1].Name=\r\ntable.ChannelTitle[2].Name=patio\r\n");
        assert_eq!(c.iter().map(|c| (c.name.as_str(), c.channel_number)).collect::<Vec<_>>(), vec![("pared beltran", 1), ("patio", 3)]);
        assert_eq!(vendor_from_mac("3c:e3:6b:56:d0:90").0, Brand::Hikvision);
    }
}
