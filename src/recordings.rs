//! Grabaciones de un NVR Dahua: búsqueda por canal y día (`mediaFileFind.cgi`) y URL RTSP de
//! reproducción (`/cam/playback`). Los instantes son hora local del grabador.

use crate::deviceinfo::{http_get_within, http_port, parse_kv};
use crate::log::EventLog;
use crate::model::{creds, host_port, pct, Brand, Host};
use crate::p2p;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use std::net::TcpStream;
use std::time::Duration;

pub const DAY: u32 = 86_400;

/// Tramo grabado dentro de un día, en segundos desde las 00:00.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub start: u32,
    pub end: u32,
    /// Grabado por un evento (movimiento, alarma), no por horario.
    pub event: bool,
}

pub fn supported(h: &Host) -> bool {
    h.brand == Brand::Dahua
}

/// `HH:MM:SS` de un segundo del día.
pub fn clock(secs: u32) -> String {
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

fn at(date: NaiveDate, secs: u32) -> NaiveDateTime {
    let s = secs.min(DAY - 1);
    date.and_time(NaiveTime::from_num_seconds_from_midnight_opt(s, 0).unwrap_or_default())
}

/// Principio de las URL de video y de la API web del grabador, credenciales incluidas. Con P2P
/// llevan el número de serie y se resuelven contra el túnel al usarlas (`p2p::resolve`).
fn rtsp_base(h: &Host) -> String {
    match tunnel_serial(h) {
        Some(serial) => format!("{}{}{}", p2p::RTSP_SCHEME, creds(h), pct(serial)),
        None => format!("rtsp://{}{}", creds(h), host_port(h)),
    }
}

fn http_base(h: &Host) -> String {
    match tunnel_serial(h) {
        Some(serial) => format!("{}{}{}", p2p::HTTP_SCHEME, creds(h), pct(serial)),
        None => format!("http://{}{}:{}", creds(h), h.host, http_port(h)),
    }
}

fn tunnel_serial(h: &Host) -> Option<&str> {
    h.p2p.then(|| h.known_serial()).flatten()
}

/// `host:puerto` de la API web, abriendo el túnel si hace falta.
fn web_authority(h: &Host, log: &EventLog) -> Result<String, String> {
    if tunnel_serial(h).is_none() {
        return Ok(format!("{}:{}", h.host, http_port(h)));
    }
    let url = p2p::resolve_waiting(&http_base(h), log, || false).map_err(|e| format!("P2P: {e}"))?;
    let rest = url.trim_start_matches("http://");
    Ok(rest.rsplit_once('@').map_or(rest, |r| r.1).to_string())
}

/// RTSP que reproduce el canal entre dos instantes del día.
pub fn playback_url(h: &Host, channel: u32, date: NaiveDate, from: u32, to: u32) -> String {
    let t = |s| at(date, s).format("%Y_%m_%d_%H_%M_%S").to_string();
    format!("{}/cam/playback?channel={channel}&subtype=0&starttime={}&endtime={}", rtsp_base(h), t(from), t(to))
}

/// Descarga HTTP del canal entre dos instantes (`.dav`). A diferencia del RTSP, que el grabador
/// entrega a tiempo real, llega tan rápido como se lea: es lo que permite acelerar. El grabador
/// rechaza rangos de muchas horas.
pub fn download_url(h: &Host, channel: u32, date: NaiveDate, from: u32, to: u32) -> String {
    let t = |s| at(date, s).format("%Y-%m-%d%%20%H:%M:%S").to_string();
    format!("{}/cgi-bin/loadfile.cgi?action=startLoad&channel={channel}&startTime={}&endTime={}&subtype=0", http_base(h), t(from), t(to))
}

/// Une los tramos contiguos (el grabador corta un archivo por hora).
pub fn blocks(segments: &[Segment]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = vec![];
    for s in segments {
        match out.last_mut() {
            Some(b) if s.start <= b.1 + 5 => b.1 = b.1.max(s.end),
            _ => out.push((s.start, s.end)),
        }
    }
    out
}

/// Desde dónde y hasta dónde reproducir si se pide el segundo `t`: ese mismo instante si está
/// grabado, o el comienzo del siguiente bloque.
pub fn resolve(blocks: &[(u32, u32)], t: u32) -> Option<(u32, u32)> {
    blocks.iter().find(|b| t + 1 < b.1).map(|&(start, end)| (t.max(start), end))
}

/// Clip más largo que se exporta: el grabador rechaza descargas de muchas horas.
pub const MAX_CLIP: u32 = 3_600;
/// Duración propuesta al empezar a marcar un clip.
const DEFAULT_CLIP: u32 = 60;

/// Clip que queda al poner en `t` el inicio (o el fin) sobre la selección actual: siempre dentro
/// de un mismo bloque grabado y sin pasar de `MAX_CLIP`. `None` si `t` cae fuera de lo grabado.
pub fn mark(blocks: &[(u32, u32)], current: Option<(u32, u32)>, t: u32, start: bool) -> Option<(u32, u32)> {
    // El fin puede caer justo en el borde de un bloque; el inicio no.
    let &(lo, hi) = blocks.iter().find(|b| if start { t >= b.0 && t < b.1 } else { t > b.0 && t <= b.1 })?;
    let other = current.map(|c| if start { c.1 } else { c.0 });
    Some(if start {
        let end = other.filter(|e| *e > t && *e <= hi).unwrap_or(t + DEFAULT_CLIP);
        (t, end.min(hi).min(t + MAX_CLIP))
    } else {
        let from = other.filter(|s| *s < t && *s >= lo).unwrap_or(t.saturating_sub(DEFAULT_CLIP));
        (from.max(lo).max(t.saturating_sub(MAX_CLIP)), t)
    })
}

/// Segmentos de una respuesta `findNextFile`, recortados al día pedido.
pub fn parse_items(text: &str, date: NaiveDate) -> Vec<Segment> {
    let kv = parse_kv(text);
    let midnight = at(date, 0);
    let secs = |v: &str| NaiveDateTime::parse_from_str(v, "%Y-%m-%d %H:%M:%S").ok().map(|t| (t - midnight).num_seconds().clamp(0, DAY as i64) as u32);
    let found: usize = kv.get("found").and_then(|v| v.parse().ok()).unwrap_or(0);
    (0..found)
        .filter_map(|i| {
            let get = |k: &str| kv.get(&format!("items[{i}].{k}")).map(String::as_str);
            let (start, end) = (secs(get("StartTime")?)?, secs(get("EndTime")?)?);
            // Los de horario llevan `Timing`/`UnMarked`; los de evento, `Event` o la lista `Events`.
            let event = get("Events[0]").is_some() || (0..4).any(|n| get(&format!("Flags[{n}]")) == Some("Event"));
            (end > start).then_some(Segment { start, end, event })
        })
        .collect()
}

/// Consulta al NVR los tramos grabados de un canal en un día. Bloquea: llamar fuera de la UI.
pub fn search(h: &Host, channel: u32, date: NaiveDate, log: &EventLog) -> Result<Vec<Segment>, String> {
    let addr = web_authority(h, log)?;
    let base = format!("http://{addr}/cgi-bin/mediaFileFind.cgi?action=");
    // Por el túnel P2P cada petición va a la nube o por UDP: necesita más margen que en la LAN.
    let patience = Duration::from_secs(if tunnel_serial(h).is_some() { 15 } else { 5 });
    let get = |q: String| http_get_within(&format!("{base}{q}"), &h.username, &h.password, patience);
    // Con un binario recién compilado macOS corta las primeras conexiones locales: se espera a que
    // el puerto abra. Solo se reintenta la conexión, nunca el usuario (el grabador bloquea cuentas).
    for _ in 0..4 {
        if TcpStream::connect(&addr).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    let created = get("factory.create".into()).ok_or("El grabador no respondió a la búsqueda. Revisa la red y que el usuario tenga permiso de reproducción.")?;
    let id = parse_kv(&created).get("result").cloned().ok_or("El grabador no permite buscar grabaciones")?;
    let time = |t: NaiveDateTime| t.format("%Y-%m-%d%%20%H:%M:%S").to_string();
    let query = format!(
        "findFile&object={id}&condition.Channel={channel}&condition.StartTime={}&condition.EndTime={}&condition.Types[0]=dav",
        time(at(date, 0)),
        time(at(date, DAY - 1))
    );
    let mut out = vec![];
    // Un día sin grabaciones hace fallar `findFile`: no es un error.
    if get(query).is_some() {
        for _ in 0..50 {
            let Some(page) = get(format!("findNextFile&object={id}&count=100")) else { break };
            let items = parse_items(&page, date);
            let found: usize = parse_kv(&page).get("found").and_then(|v| v.parse().ok()).unwrap_or(0);
            out.extend(items);
            if found < 100 {
                break;
            }
        }
    }
    let _ = get(format!("close&object={id}"));
    let _ = get(format!("destroy&object={id}"));
    out.sort_by_key(|s| s.start);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 4).unwrap()
    }

    #[test]
    fn parses_found_files_and_clips_to_the_day() {
        let text = "found=2\r\nitems[0].StartTime=2026-12-03 23:30:00\r\nitems[0].EndTime=2026-12-04 00:30:00\r\nitems[0].Flags[0]=Timing\r\nitems[0].Flags[1]=UnMarked\r\nitems[1].StartTime=2026-12-04 10:00:05\r\nitems[1].EndTime=2026-12-04 10:10:00\r\nitems[1].Flags[0]=Event\r\nitems[1].Events[0]=VideoMotion\r\n";
        assert_eq!(parse_items(text, day()), [Segment { start: 0, end: 1800, event: false }, Segment { start: 36005, end: 36600, event: true }]);
        assert!(parse_items("found=0", day()).is_empty());
    }

    #[test]
    fn builds_playback_url() {
        let mut h = Host::new("n", Brand::Dahua, "10.0.0.2", "554");
        h.username = "u".into();
        h.password = "p@ss".into();
        assert_eq!(
            playback_url(&h, 3, day(), 3_725, DAY),
            "rtsp://u:p%40ss@10.0.0.2:554/cam/playback?channel=3&subtype=0&starttime=2026_12_04_01_02_05&endtime=2026_12_04_23_59_59"
        );
        assert_eq!(
            download_url(&h, 3, day(), 3_725, 7_325),
            "http://u:p%40ss@10.0.0.2:80/cgi-bin/loadfile.cgi?action=startLoad&channel=3&startTime=2026-12-04%2001:02:05&endTime=2026-12-04%2002:02:05&subtype=0"
        );
        assert_eq!(clock(3_725), "01:02:05");
    }

    #[test]
    fn clip_marks_stay_inside_one_block() {
        let b = [(0, 7200), (9000, 9600)];
        assert_eq!(mark(&b, None, 100, true), Some((100, 160)));
        assert_eq!(mark(&b, Some((100, 160)), 400, false), Some((100, 400)));
        assert_eq!(mark(&b, Some((100, 400)), 200, true), Some((200, 400)));
        assert_eq!(mark(&b, Some((200, 400)), 500, true), Some((500, 560)), "inicio pasado el fin: clip nuevo");
        assert_eq!(mark(&b, Some((200, 400)), 50, false), Some((0, 50)), "fin antes del inicio");
        assert_eq!(mark(&b, Some((100, 160)), 7000, false), Some((3400, 7000)), "como mucho una hora");
        assert_eq!(mark(&b, Some((100, 160)), 9100, false), Some((9040, 9100)), "no cruza huecos");
        assert_eq!(mark(&b, None, 9590, true), Some((9590, 9600)));
        assert_eq!(mark(&b, None, 7200, false), Some((7140, 7200)));
        assert_eq!(mark(&b, None, 8000, true), None);
    }

    #[test]
    fn p2p_recordings_go_through_the_tunnel() {
        let mut h = Host::new("n", Brand::Dahua, "192.168.1.9", "554");
        h.username = "u".into();
        h.password = "p".into();
        h.p2p = true;
        h.info = Some(crate::deviceinfo::DeviceInfo { serial: "ABC123".into(), ..Default::default() });
        assert!(playback_url(&h, 1, day(), 0, 60).starts_with("dahuap2p://u:p@ABC123/cam/playback?"));
        assert!(download_url(&h, 1, day(), 0, 60).starts_with("dahuap2p+http://u:p@ABC123/cgi-bin/loadfile.cgi?"));
    }

    #[test]
    fn seeking_skips_gaps() {
        let seg = |start, end| Segment { start, end, event: false };
        let b = blocks(&[seg(0, 3600), seg(3600, 7200), seg(9000, 9600)]);
        assert_eq!(b, [(0, 7200), (9000, 9600)]);
        assert_eq!(resolve(&b, 100), Some((100, 7200)));
        assert_eq!(resolve(&b, 8000), Some((9000, 9600)), "un hueco salta al siguiente bloque");
        assert_eq!(resolve(&b, 7200), Some((9000, 9600)));
        assert_eq!(resolve(&b, 9600), None);
    }
}
