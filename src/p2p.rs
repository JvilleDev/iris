//! Conexión P2P a un NVR/cámara Dahua por su número de serie, para equipos
//! sin un puerto accesible desde fuera de su red (sin port-forwarding).
//!
//! Localiza el equipo a través de la nube de Dahua (easy4ipcloud), abre un
//! túnel PTCP (TCP sobre UDP, propio de Dahua) y expone un servidor RTSP
//! local (`127.0.0.1:<puerto>`) que lo reenvía, y otro HTTP para las grabaciones. `resolve` hace ese
//! trabajo a partir de una URL `dahuap2p://usuario:clave@SERIAL/ruta`,
//! devolviendo la URL `rtsp://` equivalente contra el túnel local, igual
//! que `onvif::resolve_rtsp` hace con `onvif://`.
//!
//! Protocolo reconstruido por ingeniería inversa (no hay documentación
//! oficial): basado en el trabajo de <https://github.com/khoanguyen-3fc/dh-p2p>
//! (MIT), validado aquí contra un NVR real.

use crate::log::EventLog;
use aes::Aes256;
use base64::Engine;
use hmac::Mac;
use ofb::cipher::{KeyIvInit, StreamCipher};
use sha1::Digest as _;
use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, TcpListener, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAIN_SERVER: &str = "www.easy4ipcloud.com:8800";
const CLOUD_USERNAME: &str = "cba1b29e32cb17aa46b8ff9e73c7f40b";
const CLOUD_USERKEY: &str = "996103384cdf19179e19243e959bbf8b";

// Cifra el <Info> de /info/device/{serial}: clave e IV fijos, iguales para todos los equipos.
const INFO_KEY: &[u8; 32] = b"kRjmsUB&ezmdGLL67H#$ojw@XflcaIaf";
const INFO_IV: &[u8; 16] = b"MydvJw*Iw1w&i^kk";
// IV fijo para el cifrado de LocalAddr con la clave derivada de la sesión.
const SESSION_IV: &[u8; 16] = b"2z52*lk9o6HRyJrf";

/// Puertos del equipo que se tunelizan: video en vivo y reproducción (RTSP), y la API web con la
/// que se buscan y descargan grabaciones.
const RTSP_PORT: u32 = 554;
const HTTP_PORT: u32 = 80;

type AesOfb = ofb::Ofb<Aes256>;

// ---------- Criptografía del handshake con el equipo ----------

fn to_hex_upper(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{:02X}", b)).collect()
}

/// Descifra el <Info> de /info/device/{serial} y extrae "randsalt". El
/// equipo responde con un elemento vacío si su firmware no reporta esta
/// información; entonces no hay salt y el cuerpo de autenticación debe
/// omitir <RandSalt> en vez de mandarlo vacío.
fn device_info_randsalt(info_b64: &str) -> Option<String> {
    if info_b64.is_empty() {
        return None;
    }
    let mut buf = base64::engine::general_purpose::STANDARD.decode(info_b64).ok()?;
    let mut cipher = <AesOfb as KeyIvInit>::new(INFO_KEY.into(), INFO_IV.into());
    cipher.apply_keystream(&mut buf);
    let text = String::from_utf8(buf).ok()?;

    let key_pos = text.find("\"randsalt\"")? + "\"randsalt\"".len();
    let rest = &text[key_pos..];
    let start = rest.find('"')? + 1;
    let end = rest[start..].find('"')? + start;
    Some(rest[start..end].to_string())
}

/// MD5("{usuario}:Login to {randsalt}:{clave}") en hex mayúsculas: la clave
/// de sesión de la que salen el cifrado de LocalAddr y la firma de abajo.
fn session_key(username: &str, password: &str, randsalt: &str) -> Vec<u8> {
    let msg = format!("{}:Login to {}:{}", username, randsalt, password);
    to_hex_upper(&md5::Md5::digest(msg.as_bytes())).into_bytes()
}

fn derive_cipher_key(key: &[u8], nonce: u32) -> [u8; 32] {
    let mut dk = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(key, nonce.to_string().as_bytes(), 20000, &mut dk);
    dk
}

/// Cifra `data` en AES-256-OFB bajo una clave derivada por PBKDF2(key, nonce,
/// 20000, SHA-256), en base64. Se usa para el campo LocalAddr.
fn enc_local_addr(key: &[u8], nonce: u32, data: &str) -> String {
    let dk = derive_cipher_key(key, nonce);
    let mut buf = data.as_bytes().to_vec();
    let mut cipher = <AesOfb as KeyIvInit>::new(&dk.into(), SESSION_IV.into());
    cipher.apply_keystream(&mut buf);
    base64::engine::general_purpose::STANDARD.encode(buf)
}

/// Inverso de enc_local_addr: OFB es un cifrado de flujo, así que descifrar
/// es el mismo XOR, decodificando base64 antes en vez de después.
fn dec_local_addr(key: &[u8], nonce: u32, data: &str) -> Result<String, String> {
    let dk = derive_cipher_key(key, nonce);
    let mut buf = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| "LocalAddr del equipo no es base64 válido".to_string())?;
    let mut cipher = <AesOfb as KeyIvInit>::new(&dk.into(), SESSION_IV.into());
    cipher.apply_keystream(&mut buf);
    String::from_utf8(buf).map_err(|_| "LocalAddr descifrado no es UTF-8: ¿clave incorrecta?".to_string())
}

/// Construye el bloque <CreateDate>/<DevAuth>/<Nonce>/<RandSalt>/<UserName>
/// que exige el equipo cuando pide autenticación.
/// Dahua usa nonces enteros positivos de 31 bits (como el cliente de referencia).
fn protocol_nonce() -> u32 { rand::random::<u32>() & 0x7fff_ffff }

fn auth_block(username: &str, key: &[u8], nonce: u32, randsalt: &str, payload: &str) -> String {
    let curdate = chrono::Utc::now().timestamp();
    let message = format!("{}{}{}", nonce, curdate, payload);

    type HmacSha256 = hmac::Hmac<sha2::Sha256>;
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC acepta cualquier longitud de clave");
    mac.update(message.as_bytes());
    let auth = base64::engine::general_purpose::STANDARD.encode(mac.finalize().into_bytes());

    let salt = if randsalt.is_empty() { String::new() } else { format!("<RandSalt>{}</RandSalt>", randsalt) };
    format!(
        "<CreateDate>{}</CreateDate><DevAuth>{}</DevAuth><Nonce>{}</Nonce>{}<UserName>{}</UserName>",
        curdate, auth, nonce, salt, username
    )
}

fn ip_to_bytes(addr: SocketAddr) -> Vec<u8> {
    let SocketAddr::V4(v4) = addr else { return vec![0; 6] };
    let mut bytes = v4.port().to_be_bytes().to_vec();
    bytes.extend_from_slice(&v4.ip().octets());
    bytes.iter().map(|b| !b).collect()
}

// ---------- Protocolo PTCP (TCP sobre UDP) ----------

#[derive(Clone)]
enum PTCPBody {
    Sync,
    Command(Vec<u8>),
    Payload { realm: u32, data: Vec<u8> },
    Bind(u32, u32),
    Status(u32, String),
    Heartbeat,
    Empty,
}

impl PTCPBody {
    fn parse(data: &[u8]) -> Result<PTCPBody, String> {
        if data.is_empty() {
            return Ok(PTCPBody::Empty);
        }
        if data.len() < 4 {
            return Err("paquete PTCP demasiado corto".into());
        }
        Ok(match data[0] {
            0x00 => PTCPBody::Sync,
            0x10 => {
                if data.len() < 12 {
                    return Err("payload PTCP demasiado corto".into());
                }
                let realm = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                PTCPBody::Payload { realm, data: data[12..].to_vec() }
            }
            0x11 if data.len() >= 16 => PTCPBody::Bind(
                u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
                u32::from_be_bytes([data[12], data[13], data[14], data[15]]),
            ),
            0x12 if data.len() >= 12 => {
                let realm = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                PTCPBody::Status(realm, String::from_utf8_lossy(&data[12..]).to_string())
            }
            0x13 => PTCPBody::Heartbeat,
            _ => PTCPBody::Command(data.to_vec()),
        })
    }

    fn serialize(&self) -> Vec<u8> {
        match self {
            PTCPBody::Sync => b"\x00\x03\x01\x00".to_vec(),
            PTCPBody::Command(data) => data.to_vec(),
            PTCPBody::Payload { realm, data } => {
                let header = (0x10000000u32 | data.len() as u32).to_be_bytes();
                [header.to_vec(), realm.to_be_bytes().to_vec(), 0u32.to_be_bytes().to_vec(), data.clone()].concat()
            }
            PTCPBody::Bind(realm, port) => [
                b"\x11\x00\x00\x00".to_vec(),
                realm.to_be_bytes().to_vec(),
                b"\x00\x00\x00\x00".to_vec(),
                port.to_be_bytes().to_vec(),
                b"\x7f\x00\x00\x01".to_vec(),
            ]
            .concat(),
            PTCPBody::Status(realm, status) => {
                [b"\x12\x00\x00\x00".to_vec(), realm.to_be_bytes().to_vec(), b"\x00\x00\x00\x00".to_vec(), status.as_bytes().to_vec()].concat()
            }
            PTCPBody::Heartbeat => b"\x13\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00".to_vec(),
            PTCPBody::Empty => Vec::new(),
        }
    }

    fn len(&self) -> usize {
        match self {
            PTCPBody::Sync => 4,
            PTCPBody::Command(data) => data.len(),
            PTCPBody::Payload { data, .. } => data.len() + 12,
            PTCPBody::Bind(..) => 20,
            PTCPBody::Status(_, s) => s.len() + 12,
            PTCPBody::Heartbeat => 12,
            PTCPBody::Empty => 0,
        }
    }
}

struct PTCPPacket {
    sent: u32,
    recv: u32,
    pid: u32,
    lmid: u32,
    rmid: u32,
    body: PTCPBody,
    duplicate: bool,
}

impl PTCPPacket {
    fn parse(data: &[u8]) -> Result<PTCPPacket, String> {
        if data.len() < 24 || &data[0..4] != b"PTCP" {
            return Err("paquete PTCP inválido".into());
        }
        Ok(PTCPPacket {
            sent: u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
            recv: u32::from_be_bytes([data[8], data[9], data[10], data[11]]),
            pid: u32::from_be_bytes([data[12], data[13], data[14], data[15]]),
            lmid: u32::from_be_bytes([data[16], data[17], data[18], data[19]]),
            rmid: u32::from_be_bytes([data[20], data[21], data[22], data[23]]),
            body: PTCPBody::parse(&data[24..])?,
            duplicate: false,
        })
    }

    fn serialize(&self) -> Vec<u8> {
        [
            b"PTCP".to_vec(),
            self.sent.to_be_bytes().to_vec(),
            self.recv.to_be_bytes().to_vec(),
            self.pid.to_be_bytes().to_vec(),
            self.lmid.to_be_bytes().to_vec(),
            self.rmid.to_be_bytes().to_vec(),
            self.body.serialize(),
        ]
        .concat()
    }

    fn identity_hash(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.sent, self.recv, self.pid, self.lmid, self.body.serialize()).hash(&mut h);
        h.finish()
    }
}

/// true si `candidate` viene después de `current` en una secuencia de 32
/// bits que puede dar la vuelta, tratando media vuelta como "adelante".
fn sequence_is_after(candidate: u32, current: u32) -> bool {
    candidate != current && candidate.wrapping_sub(current) < (1 << 31)
}

const RECENT_PACKET_WINDOW: usize = 1024;

struct PTCPSession {
    sent: u32,
    recv: u32,
    count: u32,
    id: u32,
    rmid: u32,
    recent: std::collections::HashSet<u64>,
    recent_order: std::collections::VecDeque<u64>,
    /// Paquetes adelantados a un hueco, por su posición en la secuencia remota.
    pending: HashMap<u32, PTCPBody>,
    gap_since: Option<Instant>,
    /// Huecos que se rellenaron con la retransmisión, y los que hubo que saltar.
    recovered: u32,
    lost: u32,
}

/// Lo que se espera una retransmisión antes de dar el hueco por perdido.
const GAP_TIMEOUT: Duration = Duration::from_secs(1);
/// Tope de paquetes retenidos tras un hueco.
const MAX_PENDING: usize = 4096;

impl PTCPSession {
    fn new() -> Self {
        Self {
            sent: 0,
            recv: 0,
            count: 0,
            id: 0,
            rmid: 0,
            recent: Default::default(),
            recent_order: Default::default(),
            pending: Default::default(),
            gap_since: None,
            recovered: 0,
            lost: 0,
        }
    }

    /// Recepción en orden para el túnel en marcha: `recv` (lo que se confirma al
    /// equipo) solo avanza sin huecos, para que reenvíe lo perdido, y los cuerpos
    /// salen en secuencia. Sin esto el video llega con agujeros y se ve roto.
    fn receive(&mut self, packet: PTCPPacket, now: Instant) -> Vec<PTCPBody> {
        self.rmid = packet.lmid;
        // Vacíos (solo confirman) y ya entregados: nada que repartir.
        if packet.body.len() == 0 || sequence_is_after(self.recv, packet.sent) {
            return Vec::new();
        }
        let fills_gap = packet.sent == self.recv && !self.pending.is_empty();
        self.pending.insert(packet.sent, packet.body);
        let mut out = Vec::new();
        self.drain(&mut out);
        if fills_gap {
            self.recovered += 1;
        }
        let expired = self.gap_since.is_some_and(|t| now.duration_since(t) >= GAP_TIMEOUT);
        if expired || self.pending.len() > MAX_PENDING {
            // El equipo no reenvió: se sigue desde lo siguiente que sí llegó.
            let recv = self.recv;
            if let Some(next) = self.pending.keys().copied().min_by_key(|k| k.wrapping_sub(recv)) {
                self.recv = next;
                self.lost += 1;
                self.drain(&mut out);
            }
        }
        if self.pending.is_empty() {
            self.gap_since = None;
        } else if !out.is_empty() || self.gap_since.is_none() {
            self.gap_since = Some(now);
        }
        out
    }

    fn drain(&mut self, out: &mut Vec<PTCPBody>) {
        while let Some(body) = self.pending.remove(&self.recv) {
            self.recv = self.recv.wrapping_add(body.len() as u32);
            out.push(body);
        }
    }

    fn make(&mut self, body: PTCPBody) -> PTCPPacket {
        let pid = match body {
            PTCPBody::Sync => 0x0002FFFF,
            _ => 0x0000FFFF - self.count,
        };
        let packet = PTCPPacket { sent: self.sent, recv: self.recv, pid, lmid: self.id, rmid: self.rmid, body: body.clone(), duplicate: false };
        self.sent += body.len() as u32;
        self.id += 1;
        self.count += match body {
            PTCPBody::Sync | PTCPBody::Empty => 0,
            _ => 1,
        };
        packet
    }

    /// Marca retransmisiones (mismo paquete ya visto) para no contarlas dos
    /// veces, y avanza `recv` con el offset remoto real (tolera que dé la
    /// vuelta) en vez de sumar cada cuerpo recibido, lo que confirmaría
    /// bytes que nunca se enviaron y acabaría bloqueando la ventana.
    fn accept(&mut self, mut packet: PTCPPacket) -> PTCPPacket {
        let identity = packet.identity_hash();
        if self.recent.contains(&identity) {
            packet.duplicate = true;
            self.rmid = packet.lmid;
            return packet;
        }
        self.recent.insert(identity);
        self.recent_order.push_back(identity);
        if self.recent_order.len() > RECENT_PACKET_WINDOW {
            if let Some(old) = self.recent_order.pop_front() {
                self.recent.remove(&old);
            }
        }
        let remote_end = packet.sent.wrapping_add(packet.body.len() as u32);
        if sequence_is_after(remote_end, self.recv) {
            self.recv = remote_end;
        }
        self.rmid = packet.lmid;
        packet
    }
}

fn ptcp_send(socket: &UdpSocket, packet: &PTCPPacket) -> Result<(), String> {
    socket.send(&packet.serialize()).map_err(|e| format!("enviando PTCP: {e}")).map(|_| ())
}

fn ptcp_recv(socket: &UdpSocket, context: &str) -> Result<PTCPPacket, String> {
    let mut buf = [0u8; 4096];
    // Se saltan los rezagados que no son PTCP (respuestas de la nube o del paso por el router
    // que llegan cuando ya no se les espera).
    let mut strays = 0;
    loop {
        let n = socket.recv(&mut buf).map_err(|e| format!("esperando {context}: {}", io_reason(&e)))?;
        match PTCPPacket::parse(&buf[..n]) {
            Err(_) if strays < 8 => strays += 1,
            parsed => return parsed,
        }
    }
}

/// Espera por avisos que pueden no llegar nunca: se sigue igual sin ellos.
const OPTIONAL_WAIT: Duration = Duration::from_millis(500);

/// Lee y descarta hasta `max` datagramas opcionales; al primer silencio se sigue.
fn drain_optional(socket: &UdpSocket, max: usize) {
    let mut buf = [0u8; 4096];
    socket.set_read_timeout(Some(OPTIONAL_WAIT)).ok();
    for _ in 0..max {
        if socket.recv(&mut buf).is_err() {
            break;
        }
    }
    socket.set_read_timeout(Some(UDP_TIMEOUT)).ok();
}

/// Un tiempo de espera agotado llega como «Resource temporarily unavailable (os error 35)» en
/// macOS: se dice lo que es.
fn io_reason(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => "no llegó respuesta a tiempo".into(),
        _ => e.to_string(),
    }
}

/// La nube y el relay contestan, pero el equipo calla al pedirle el canal.
const DEVICE_SILENT: &str = "el equipo no respondió al abrir el canal. Revisa usuario y contraseña, que el serial sea el suyo y que esté en línea con el P2P activado";
/// El equipo contestó, pero la nube no había dado el dato con el que descifrarle.
const UNREADABLE_WITHOUT_SALT: &str = "no se pudo leer la respuesta del equipo: la nube no dio su dato de autenticación";
/// Contesta a través de la nube: se le da más margen que a ella.
const CHANNEL_TIMEOUT: Duration = Duration::from_secs(10);

fn channel_reply(socket: &UdpSocket) -> Result<DhResponse, String> {
    let mut buf = [0u8; 4096];
    let n = socket.recv(&mut buf).map_err(|e| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => DEVICE_SILENT.to_string(),
        _ => format!("abriendo el canal: {e}"),
    })?;
    parse_dh_response(&String::from_utf8_lossy(&buf[..n]))
}

// ---------- Peticiones DHGET/DHPOST (localizar el equipo en la nube) ----------

struct DhResponse {
    code: u16,
    status: String,
    body: Option<HashMap<String, String>>,
    cseq: Option<u32>,
}

fn parse_xml_flat(xml: &str) -> HashMap<String, String> {
    // Analizador mínimo: basta con los elementos planos que usa este protocolo
    // (sin atributos ni anidación irregular), así que evita traer un crate XML.
    let mut map = HashMap::new();
    let mut stack: Vec<String> = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        let text_before = &rest[..lt];
        rest = &rest[lt..];
        // Declaración (`<?xml ...?>`) o comentario (`<!-- ... -->`): se saltan
        // enteros, no son un elemento y no deben quedarse apilados para siempre.
        if rest.starts_with("<?") {
            match rest.find("?>") {
                Some(end) => {
                    rest = &rest[end + 2..];
                    continue;
                }
                None => break,
            }
        }
        if rest.starts_with("<!--") {
            match rest.find("-->") {
                Some(end) => {
                    rest = &rest[end + 3..];
                    continue;
                }
                None => break,
            }
        }
        let Some(gt) = rest.find('>') else { break };
        let tag = &rest[1..gt];
        if let Some(name) = tag.strip_prefix('/') {
            if !stack.is_empty() {
                let value = text_before.trim();
                if !value.is_empty() {
                    map.insert(stack.join("/"), value.to_string());
                }
                if stack.last().map(String::as_str) == Some(name) {
                    stack.pop();
                }
            }
        } else if let Some(name) = tag.strip_suffix('/') {
            let _ = name; // elemento vacío autocontenido: sin texto que guardar
        } else {
            stack.push(tag.to_string());
        }
        rest = &rest[gt + 1..];
    }
    map
}

fn parse_dh_response(raw: &str) -> Result<DhResponse, String> {
    let (head, body) = raw.split_once("\r\n\r\n").ok_or("respuesta HTTP sin cabecera/cuerpo")?;
    let mut lines = head.split("\r\n");
    let status_line = lines.next().ok_or("respuesta HTTP vacía")?;
    let mut parts = status_line.split(' ');
    parts.next();
    let code: u16 = parts.next().and_then(|c| c.parse().ok()).ok_or("código de estado inválido")?;
    let status = parts.next().unwrap_or("").to_string();
    let cseq = lines.find_map(|l| l.strip_prefix("CSeq: ")?.trim().parse().ok());
    let body = if body.trim().is_empty() { None } else { Some(parse_xml_flat(body)) };
    Ok(DhResponse { code, status, body, cseq })
}

fn dh_request(socket: &UdpSocket, path: &str, body: Option<&str>, seq: &mut u32) -> Result<(), String> {
    dh_request_to(socket, None, path, body, seq)
}
fn dh_request_to(socket: &UdpSocket, target: Option<SocketAddr>, path: &str, body: Option<&str>, seq: &mut u32) -> Result<(), String> {
    let method = if body.is_some() { "DHPOST" } else { "DHGET" };
    let body = body.unwrap_or("");
    let content_headers = if method == "DHPOST" { format!("Content-Type: \r\nContent-Length: {}\r\n", body.len()) } else { String::new() };
    let nonce = protocol_nonce();
    let currdate = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let pwd = format!("{}{}DHP2P:{}:{}", nonce, currdate, CLOUD_USERNAME, CLOUD_USERKEY);
    let digest = base64::engine::general_purpose::STANDARD.encode(sha1::Sha1::digest(pwd.as_bytes()));
    *seq += 1;
    let req = format!(
        "{method} {path} HTTP/1.1\r\nCSeq: {seq}\r\nAuthorization: WSSE profile=\"UsernameToken\"\r\nX-WSSE: UsernameToken Username=\"{CLOUD_USERNAME}\", PasswordDigest=\"{digest}\", Nonce=\"{nonce}\", Created=\"{currdate}\"\r\n{content_headers}\r\n{body}"
    );
    match target { Some(addr) => socket.send_to(req.as_bytes(), addr), None => socket.send(req.as_bytes()) }.map_err(|e| format!("enviando a la nube: {e}"))?;
    Ok(())
}

/// Un paquete de la nube perdido no debe tumbar todo el intercambio: se
/// reintenta la petición hasta `attempts` veces antes de darse por vencido.
fn dh_round_trip(socket: &UdpSocket, path: &str, body: Option<&str>, seq: &mut u32, attempts: u32) -> Result<DhResponse, String> {
    dh_round_trip_to(socket, None, path, body, seq, attempts)
}
fn dh_round_trip_to(socket: &UdpSocket, target: Option<SocketAddr>, path: &str, body: Option<&str>, seq: &mut u32, attempts: u32) -> Result<DhResponse, String> {
    let mut last_err = String::new();
    for _ in 0..attempts {
        dh_request_to(socket, target, path, body, seq)?;
        let expected_cseq = *seq;
        let mut buf = [0u8; 4096];
        // Puede llegar algo que no es la respuesta real a ESTA petición: una
        // 1xx provisional, o un paquete rezagado de una petición anterior
        // que seguía en la cola del socket (el servidor reenvía duplicados).
        // Se descarta por su CSeq y se sigue leyendo, acotado.
        for _ in 0..2 {
            match socket.recv_from(&mut buf) {
                Ok((_, source)) if target.is_some_and(|t| t != source) => continue,
                Ok((n, _)) => {
                    let res = parse_dh_response(&String::from_utf8_lossy(&buf[..n]))?;
                    if res.code < 200 || res.cseq.is_some_and(|c| c != expected_cseq) {
                        continue;
                    }
                    return Ok(res);
                }
                Err(e) => {
                    last_err = format!("sin respuesta de la nube: {}", io_reason(&e));
                    break;
                }
            }
        }
    }
    Err(last_err)
}

fn require_ok(res: DhResponse, context: &str) -> Result<DhResponse, String> {
    if res.code >= 300 {
        return Err(format!("{context}: {} {}", res.code, res.status));
    }
    Ok(res)
}

fn field<'a>(body: &'a Option<HashMap<String, String>>, key: &str) -> Result<&'a str, String> {
    body.as_ref().and_then(|b| b.get(key)).map(String::as_str).ok_or_else(|| format!("respuesta sin campo {key}"))
}

// ---------- Handshake completo: de serial a socket conectado al equipo ----------

// Perder algún paquete UDP por el camino es normal en este protocolo: en las
// pruebas, un intento que se atasca casi nunca se recupera solo, pero el
// SIGUIENTE intento completo suele tardar un par de segundos. Por eso conviene
// fallar pronto y dejar que se repita entero, en vez de esperar mucho a que
// llegue algo que probablemente ya no va a llegar.
const UDP_TIMEOUT: Duration = Duration::from_secs(5);

/// Repite el mismo SYN PTCP si se pierde; no avanza la secuencia en cada reenvío.
fn relay_sync(socket: &UdpSocket, session: &mut PTCPSession) -> Result<(), String> {
    let original = socket.read_timeout().map_err(|e| e.to_string())?;
    socket.set_read_timeout(Some(Duration::from_millis(1500))).map_err(|e| e.to_string())?;
    let result = (|| {
        let sync = session.make(PTCPBody::Sync);
        for _ in 0..3 {
            ptcp_send(socket, &sync)?;
            let deadline = Instant::now() + Duration::from_millis(1500);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() { break; }
                socket.set_read_timeout(Some(left.max(Duration::from_millis(1)))).map_err(|e| e.to_string())?;
                let packet = match ptcp_recv(socket, "la confirmación del relay") {
                    Ok(packet) => session.accept(packet),
                    Err(e) if e == "esperando la confirmación del relay: no llegó respuesta a tiempo" => break,
                    Err(e) => return Err(e),
                };
                if !packet.duplicate && matches!(packet.body, PTCPBody::Sync) { return Ok(()); }
                if !matches!(packet.body, PTCPBody::Empty) { ptcp_send(socket, &session.make(PTCPBody::Empty))?; }
            }
        }
        Err("esperando la confirmación del relay: no llegó respuesta a tiempo".into())
    })();
    let _ = socket.set_read_timeout(original);
    result
}

/// UDP puede perder el primer sondeo: repetirlo con el mismo identificador antes de reiniciar
/// todo el handshake. Se descartan respuestas demasiado cortas sin leer bytes inexistentes.
fn nat_probe(socket: &UdpSocket, probe: &[u8]) -> Result<Vec<u8>, String> {
    let original = socket.read_timeout().map_err(|e| e.to_string())?;
    socket.set_read_timeout(Some(Duration::from_millis(1500))).map_err(|e| e.to_string())?;
    let result = (|| {
        let mut buf = [0u8; 4096];
        for _ in 0..3 {
            socket.send(probe).map_err(|e| format!("sondeando el equipo: {e}"))?;
            let deadline = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < deadline {
                socket.set_read_timeout(Some(deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)))).map_err(|e| e.to_string())?;
                match socket.recv(&mut buf) {
                    Ok(n) if n >= 20 => return Ok(buf[8..20].to_vec()),
                    Ok(_) => continue,
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => break,
                    Err(e) => return Err(format!("sondeando el equipo: {e}")),
                }
            }
        }
        Err("el equipo no respondió al intentar atravesar el NAT".to_string())
    })();
    let _ = socket.set_read_timeout(original);
    result
}

/// Durante el cambio de servidor pueden llegar tanto la respuesta de la nube como el aviso
/// del agente. El socket aún no está conectado para no descartar ninguno de los dos.
fn wait_relay_notice(socket: &UdpSocket, cloud: SocketAddr, agent: SocketAddr, timeout: Duration) -> Result<bool, String> {
    let deadline = Instant::now() + timeout;
    let mut notice = [0u8; 4096];
    while Instant::now() < deadline {
        socket.set_read_timeout(Some(deadline.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)))).map_err(|e| e.to_string())?;
        match socket.recv_from(&mut notice) {
            Ok((_, source)) if source == agent => return Ok(true),
            Ok((n, source)) if source == cloud => {
                if let Ok(response) = parse_dh_response(&String::from_utf8_lossy(&notice[..n])) {
                    if response.code >= 400 { return Err(format!("relay-channel: {} {}", response.code, response.status)); }
                }
            }
            Ok(_) => continue,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => return Ok(false),
            Err(e) => return Err(format!("esperando el relay: {e}")),
        }
    }
    Ok(false)
}

fn resolve_udp(address: &str) -> Result<SocketAddr, String> {
    address.to_socket_addrs().map_err(|e| format!("resolviendo servidor P2P: {e}"))?.find(SocketAddr::is_ipv4).ok_or_else(|| "servidor P2P sin dirección IPv4".to_string())
}

fn p2p_handshake(serial: &str, username: &str, password: &str, log: &EventLog, relay_mode: bool) -> Result<(UdpSocket, PTCPSession), String> {
    let mut cseq = 0u32;
    // Cuánto tarda cada tramo, para saber dónde se va el tiempo.
    let started = Instant::now();
    let mut laps: Vec<(&str, Instant)> = vec![];

    let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("abriendo socket UDP: {e}"))?;
    socket.set_read_timeout(Some(UDP_TIMEOUT)).ok();
    socket.connect(MAIN_SERVER).map_err(|e| format!("conectando a la nube de Dahua: {e}"))?;

    require_ok(dh_round_trip(&socket, "/probe/p2psrv", None, &mut cseq, 3)?, "probe/p2psrv")?;
    let res = require_ok(dh_round_trip(&socket, &format!("/online/p2psrv/{serial}"), None, &mut cseq, 3)?, "online/p2psrv")?;
    let p2psrv = field(&res.body, "body/US")?.to_string();

    let res = require_ok(dh_round_trip(&socket, "/online/relay", None, &mut cseq, 3)?, "online/relay")?;
    let relay = field(&res.body, "body/Address")?.to_string();

    let socket2 = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("abriendo segundo socket UDP: {e}"))?;
    socket2.set_read_timeout(Some(UDP_TIMEOUT)).ok();
    let cloud = socket.peer_addr().map_err(|e| e.to_string())?;
    let p2psrv = resolve_udp(&p2psrv)?;
    require_ok(dh_round_trip_to(&socket2, Some(p2psrv), &format!("/probe/device/{serial}"), None, &mut cseq, 3)?, "probe/device")?;

    let has_creds = !username.is_empty();
    let mut no_salt = false;
    let randsalt = if has_creds {
        let res = dh_round_trip_to(&socket2, Some(p2psrv), &format!("/info/device/{serial}"), None, &mut cseq, 3)?;
        let code = res.code;
        let salt = res.body.and_then(|b| b.get("body/Info").cloned()).and_then(|i| device_info_randsalt(&i));
        if salt.is_none() {
            // Hay equipos sin este dato; si luego no se les entiende, es la causa.
            no_salt = true;
            log.info(format!("P2P {serial}: la nube no dio el dato de autenticación del equipo (info/device {code}); se sigue sin él"));
        }
        salt.unwrap_or_default()
    } else {
        String::new()
    };

    let cid: [u8; 8] = rand::random();
    let cid_str = cid.iter().map(|b| format!("{b:x}")).collect::<Vec<_>>().join(" ");
    let laddr_plain = format!("127.0.0.1:{}", socket.local_addr().map_err(|e| e.to_string())?.port());

    let key = has_creds.then(|| session_key(username, password, &randsalt));
    let channel_nonce = protocol_nonce();

    let channel_body = match &key {
        Some(key) => {
            let laddr_enc = enc_local_addr(key, channel_nonce, &laddr_plain);
            let auth = auth_block(username, key, channel_nonce, &randsalt, &laddr_enc);
            format!(
                "<body>{auth}<Identify>{cid_str}</Identify><IpEncrptV2>true</IpEncrptV2><LocalAddr>{laddr_enc}</LocalAddr><version>5.0.0</version></body>"
            )
        }
        None => format!("<body><Identify>{cid_str}</Identify><IpEncrpt>true</IpEncrpt><LocalAddr>{laddr_plain}</LocalAddr><version>5.0.0</version></body>"),
    };

    laps.push(("nube", Instant::now()));
    dh_request(&socket, &format!("/device/{serial}/p2p-channel"), Some(&channel_body), &mut cseq)?;
    // `cseq` es compartido con `socket2` (igual que en el protocolo original) y
    // sigue subiendo con sus peticiones antes de que se lea esta respuesta.
    let channel_cseq = cseq;

    let relay = resolve_udp(&relay)?;
    let res = require_ok(dh_round_trip_to(&socket2, Some(relay), "/relay/agent", None, &mut cseq, 3)?, "relay/agent")?;
    let token = field(&res.body, "body/Token")?.to_string();
    let agent = field(&res.body, "body/Agent")?.to_string();

    let agent_addr = resolve_udp(&agent)?;
    require_ok(dh_round_trip_to(&socket2, Some(agent_addr), &format!("/relay/start/{token}"), Some("<body><Client>:0</Client></body>"), &mut cseq, 3)?, "relay/start")?;

    laps.push(("relay", Instant::now()));
    // Respuesta al p2p-channel: puede llegar precedida de un 100 provisional, o
    // detrás de algún rezagado de una petición anterior (se descarta por CSeq).
    socket.set_read_timeout(Some(CHANNEL_TIMEOUT)).ok();
    let mut res = channel_reply(&socket)?;
    for _ in 0..3 {
        if res.code >= 200 && res.cseq.is_none_or(|c| c == channel_cseq) {
            break;
        }
        res = channel_reply(&socket)?;
    }
    socket.set_read_timeout(Some(UDP_TIMEOUT)).ok();
    if res.code == 403 && key.is_none() {
        return Err("el equipo exige usuario y clave para la conexión P2P".into());
    }
    let res = require_ok(res, "abriendo el canal P2P")?;

    let device_laddr_raw = field(&res.body, "body/LocalAddr")?.to_string();
    let device_nonce = if key.is_some() {
        Some(field(&res.body, "body/Nonce")?.parse::<u32>().map_err(|_| "Nonce del equipo inválido".to_string())?)
    } else { None };
    let device_laddr = match (&key, device_nonce) {
        (Some(key), Some(nonce)) => dec_local_addr(key, nonce, &device_laddr_raw),
        _ => Ok(device_laddr_raw),
    };
    let device: SocketAddr = field(&res.body, "body/PubAddr")?.parse().map_err(|_| "PubAddr del equipo inválido".to_string())?;
    let device_laddr: SocketAddr = device_laddr
        .and_then(|a| a.parse().map_err(|_| "LocalAddr del equipo inválido".to_string()))
        // Sin el dato de la nube la clave sale mal y lo que responde el equipo no se entiende.
        .map_err(|e| if no_salt { UNREADABLE_WITHOUT_SALT.to_string() } else { e })?;

    socket.connect(device).map_err(|e| format!("conectando al equipo: {e}"))?;

    let relay_auth = match &key {
        Some(key) => auth_block(username, key, protocol_nonce(), &randsalt, ""),
        None => String::new(),
    };
    dh_request_to(&socket2, Some(cloud), &format!("/device/{serial}/relay-channel"), Some(&format!("<body>{relay_auth}<agentAddr>{agent}</agentAddr></body>")), &mut cseq)?;
    laps.push(("canal", Instant::now()));
    // El agente anuncia que está listo después de relay-channel. En algunas redes tarda
    // más de los 500 ms usados para otros avisos opcionales; no mandar SYN demasiado pronto.
    let ready = wait_relay_notice(&socket2, cloud, agent_addr, Duration::from_secs(3))?;
    socket2.connect(agent_addr).map_err(|e| format!("conectando al agente del relay: {e}"))?;
    socket2.set_read_timeout(Some(UDP_TIMEOUT)).ok();
    if !ready {
        log.info(format!("P2P {serial}: el agente no confirmó que estuviera listo; intentando sincronizar"));
    }

    let mut session = PTCPSession::new();
    relay_sync(&socket2, &mut session)?;
    // El relay puede transportar el túnel entero cuando el NAT impide una ruta directa.
    if relay_mode {
        log.info(format!("P2P {serial}: usando relay para el túnel"));
        return Ok((socket2, session));
    }

    // Pide la firma con la que el equipo autentica el túnel final.
    ptcp_send(&socket2, &session.make(PTCPBody::Command(b"\x17\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00".to_vec())))?;
    let sign = loop {
        let packet = session.accept(ptcp_recv(&socket2, "la firma del relay")?);
        if packet.duplicate {
            if !matches!(packet.body, PTCPBody::Empty) {
                ptcp_send(&socket2, &session.make(PTCPBody::Empty))?;
            }
            continue;
        }
        match packet.body {
            PTCPBody::Command(c) if c.first() == Some(&0x18) && c.len() >= 16 => break c[12..].to_vec(),
            PTCPBody::Empty => {}
            _ => ptcp_send(&socket2, &session.make(PTCPBody::Empty))?,
        }
    };

    laps.push(("firma", Instant::now()));
    // Atraviesa el NAT directamente con el equipo (sin relay para el video).
    let cookie: [u8; 4] = rand::random();
    let trans_id: [u8; 12] = rand::random();
    let cid_inv: Vec<u8> = cid.iter().map(|b| !b).collect();

    let probe = [b"\xff\xfe\xff\xe7".to_vec(), cookie.to_vec(), trans_id.to_vec(), b"\x7f\xd5\xff\xf7".to_vec(), cid_inv.clone(), b"\xff\xfb\xff\xf7\xff\xfe".to_vec(), ip_to_bytes(device)].concat();
    let rtrans_id = nat_probe(&socket, &probe)?;

    let ack = [b"\xfe\xfe\xff\xe7".to_vec(), cookie.to_vec(), rtrans_id, b"\x7f\xd6\xff\xf7".to_vec(), cid_inv, b"\xff\xfb\xff\xf7\xff\xfe".to_vec(), ip_to_bytes(device_laddr)].concat();
    socket.send(&ack).map_err(|e| format!("confirmando NAT: {e}"))?;
    drain_optional(&socket, 5);

    // Sesión PTCP de verdad, ya hablando directo con el equipo.
    let mut session = PTCPSession::new();
    ptcp_send(&socket, &session.make(PTCPBody::Sync))?;
    loop {
        let packet = session.accept(ptcp_recv(&socket, "la confirmación directa del equipo")?);
        if packet.duplicate {
            if !matches!(packet.body, PTCPBody::Empty) {
                ptcp_send(&socket, &session.make(PTCPBody::Empty))?;
            }
            continue;
        }
        match packet.body {
            PTCPBody::Sync => break,
            PTCPBody::Empty => {}
            _ => ptcp_send(&socket, &session.make(PTCPBody::Empty))?,
        }
    }

    ptcp_send(&socket, &session.make(PTCPBody::Command([b"\x19\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00".to_vec(), sign].concat())))?;
    loop {
        let packet = session.accept(ptcp_recv(&socket, "la aceptación de la firma")?);
        if packet.duplicate {
            if !matches!(packet.body, PTCPBody::Empty) {
                ptcp_send(&socket, &session.make(PTCPBody::Empty))?;
            }
            continue;
        }
        match packet.body {
            PTCPBody::Command(c) if c.first() == Some(&0x1A) => break,
            PTCPBody::Empty => {}
            _ => ptcp_send(&socket, &session.make(PTCPBody::Empty))?,
        }
    }

    ptcp_send(&socket, &session.make(PTCPBody::Command(b"\x1b\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00".to_vec())))?;
    loop {
        let packet = session.accept(ptcp_recv(&socket, "la confirmación final del túnel")?);
        if packet.duplicate {
            if !matches!(packet.body, PTCPBody::Empty) {
                ptcp_send(&socket, &session.make(PTCPBody::Empty))?;
            }
            continue;
        }
        match packet.body {
            PTCPBody::Empty => break,
            _ => ptcp_send(&socket, &session.make(PTCPBody::Empty))?,
        }
    }

    laps.push(("directo", Instant::now()));
    let mut from = started;
    let spent: Vec<String> = laps.iter().map(|(name, at)| format!("{name} {:.1}", at.duration_since(std::mem::replace(&mut from, *at)).as_secs_f32())).collect();
    log.info(format!("P2P {serial}: tiempos (s): {}", spent.join(" · ")));
    Ok((socket, session))
}

/// Equipos que solo contestaron sin el bloque de autenticación P2P (firmwares antiguos): la
/// próxima vez, aun tras reiniciar, se les pide así directamente y se ahorra la espera.
fn plain_devices() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(std::fs::read_to_string(plain_file()).unwrap_or_default().lines().map(str::to_string).collect()))
}

fn plain_file() -> std::path::PathBuf {
    crate::store::data_dir().join("p2p-clasico.txt")
}

/// Recuerda (o olvida) que `serial` usa el canal clásico.
fn remember_plain(serial: &str, plain: bool) {
    let mut set = plain_devices().lock().unwrap();
    if plain {
        set.insert(serial.to_string());
    } else {
        set.remove(serial);
    }
    // Si no se puede guardar, solo se vuelve a esperar una vez al reabrir.
    let _ = std::fs::write(plain_file(), set.iter().map(|s| format!("{s}\n")).collect::<String>());
}

/// Abre el túnel. Si el canal autenticado no funciona se prueba el clásico, que no manda la
/// clave (así no se arriesga un bloqueo): el video sigue pidiéndola por el túnel.
fn open_tunnel(serial: &str, username: &str, password: &str, log: &EventLog) -> Result<Tunnel, String> {
    let known = plain_devices().lock().unwrap().contains(serial);
    let (result, remember) = pick_channel(known, !username.is_empty(), |plain| {
        if plain != known {
            let which = if plain { "clásico" } else { "autenticado" };
            log.info(format!("P2P {serial}: se prueba el canal {which}…"));
        }
        let (user, pass) = if plain { ("", "") } else { (username, password) };
        start_tunnel(serial, user, pass, log).inspect_err(|e| {
            if plain != known {
                log.info(format!("P2P {serial}: ese canal tampoco: {e}"));
            }
        })
    });
    if let Some(plain) = remember {
        remember_plain(serial, plain);
    }
    result
}

/// Qué canal usar. `attempt(true)` es el clásico. Primero va el que funcionó la última vez y,
/// si el fallo apunta a que no es el suyo, el otro. Lo recordado solo cambia cuando el otro
/// funciona: un corte de red no hace olvidar nada. Devuelve el resultado y qué recordar.
fn pick_channel<T>(known_plain: bool, has_creds: bool, mut attempt: impl FnMut(bool) -> Result<T, String>) -> (Result<T, String>, Option<bool>) {
    let first = known_plain || !has_creds;
    let error = match attempt(first) {
        Ok(t) => return (Ok(t), None),
        Err(e) => e,
    };
    let try_other = has_creds && (error == DEVICE_SILENT || (!first && error == UNREADABLE_WITHOUT_SALT));
    match try_other.then(|| attempt(!first)) {
        Some(Ok(t)) => (Ok(t), Some(!first)),
        _ => (Err(error), None),
    }
}

// ---------- Túnel en marcha: hilos que mueven datos entre el equipo y ffmpeg ----------

enum PTCPEvent {
    Heartbeat,
    /// Realm y puerto del equipo.
    Connect(u32, u32),
    Disconnect(u32),
    Data(u32, Vec<u8>),
}

/// Puertos locales que llevan a los del equipo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ports {
    pub rtsp: u16,
    pub http: u16,
}

struct Tunnel {
    ports: Ports,
    healthy: Arc<AtomicBool>,
}

/// Datos que llegan del equipo y aviso de `CONN`, por conexión local (realm).
type Realms<T> = Arc<Mutex<HashMap<u32, mpsc::Sender<T>>>>;

/// Tiempo sin recibir nada del equipo (que contesta a un ping cada 5 s) para dar el túnel por muerto.
const SILENCE_LIMIT: Duration = Duration::from_secs(12);

fn mark_unhealthy(healthy: &AtomicBool) {
    healthy.store(false, Ordering::Release);
}

/// Por un solo socket UDP entra el video de todos los canales: con el búfer del
/// sistema, la ráfaga de unos cuantos fotogramas clave ya lo desborda.
#[cfg(unix)]
fn grow_receive_buffer(socket: &UdpSocket) {
    use std::os::fd::AsRawFd;
    let size: libc::c_int = 4 << 20;
    // SAFETY: descriptor válido mientras vive `socket`; el puntero y el tamaño son de `size`.
    unsafe {
        libc::setsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, libc::SO_RCVBUF, (&size as *const libc::c_int).cast(), std::mem::size_of_val(&size) as libc::socklen_t);
    }
}

// shortcut: en Windows queda el búfer por defecto; ajustarlo si allí se ven cortes.
#[cfg(not(unix))]
fn grow_receive_buffer(_: &UdpSocket) {}

fn start_tunnel(serial: &str, username: &str, password: &str, log: &EventLog) -> Result<Tunnel, String> {
    // Una vez que la ruta directa falla por NAT, abrir relay primero evita gastar la
    // próxima sesión válida en otro intento directo que previsiblemente fallará.
    static RELAY_DEVICES: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let relay_devices = RELAY_DEVICES.get_or_init(|| Mutex::new(HashSet::new()));
    let prefer_relay = relay_devices.lock().unwrap().contains(serial);
    let (socket, session) = if prefer_relay {
        p2p_handshake(serial, username, password, log, true)?
    } else { match p2p_handshake(serial, username, password, log, false) {
        Ok(connection) => connection,
        Err(e) if e == "el equipo no respondió al intentar atravesar el NAT" => {
            relay_devices.lock().unwrap().insert(serial.to_string());
            log.info(format!("P2P {serial}: conexión directa sin respuesta; probando por relay…"));
            p2p_handshake(serial, username, password, log, true).map_err(|relay_error| format!("{e}; relay: {relay_error}"))?
        }
        Err(e) => return Err(e),
    }};
    grow_receive_buffer(&socket);
    let socket = Arc::new(socket);
    let session = Arc::new(Mutex::new(session));
    let healthy = Arc::new(AtomicBool::new(true));

    let listen = || -> Result<(TcpListener, u16), String> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("abriendo puerto local: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        Ok((listener, port))
    };
    let ((rtsp, rtsp_port), (http, http_port)) = (listen()?, listen()?);

    let channels: Realms<Vec<u8>> = Default::default();
    let conn_ready: Realms<bool> = Default::default();
    let (dh_tx, dh_rx) = mpsc::channel::<PTCPEvent>();

    // Escribe hacia el equipo lo que generan el accept-loop, los lectores de
    // cada conexión TCP y los pings.
    {
        let socket = socket.clone();
        let session = session.clone();
        let healthy = healthy.clone();
        let log = log.clone();
        let serial = serial.to_string();
        std::thread::Builder::new().name(format!("p2p-write-{serial}")).spawn(move || {
            for ev in dh_rx {
                let packet = {
                    let mut s = session.lock().unwrap();
                    match ev {
                        PTCPEvent::Heartbeat => s.make(PTCPBody::Heartbeat),
                        PTCPEvent::Connect(realm, port) => s.make(PTCPBody::Bind(realm, port)),
                        PTCPEvent::Disconnect(realm) => s.make(PTCPBody::Status(realm, "DISC".to_string())),
                        PTCPEvent::Data(realm, data) => s.make(PTCPBody::Payload { realm, data }),
                    }
                };
                if !healthy.load(Ordering::Acquire) {
                    break;
                }
                // En un socket UDP conectado, un «Connection refused» es el aviso de un
                // paquete anterior y este no sale: se repite. Si el túnel murió de verdad,
                // lo decide el hilo de lectura por el silencio.
                if ptcp_send(&socket, &packet).is_err() {
                    std::thread::sleep(Duration::from_millis(100));
                    if let Err(e) = ptcp_send(&socket, &packet) {
                        log.warn(format!("P2P {serial}: {e}"));
                    }
                }
            }
        }).ok();
    }

    // Lee del equipo: reparte los datos por canal y marca los `CONN` listos.
    {
        let socket = socket.clone();
        let session = session.clone();
        let channels = channels.clone();
        let conn_ready = conn_ready.clone();
        let healthy = healthy.clone();
        let log = log.clone();
        let serial = serial.to_string();
        std::thread::Builder::new().name(format!("p2p-read-{serial}")).spawn(move || {
            socket.set_read_timeout(Some(Duration::from_secs(1))).ok();
            let (mut reported, mut counts) = (Instant::now(), (0, 0));
            let mut heard = Instant::now();
            loop {
                let packet = match ptcp_recv(&socket, "el equipo (túnel en marcha)") {
                    Ok(p) => p,
                    // Un error suelto no tumba el túnel; el silencio prolongado, sí.
                    Err(e) if heard.elapsed() >= SILENCE_LIMIT => {
                        log.warn(format!("P2P {serial}: {e}. Se reabre el túnel"));
                        break;
                    }
                    Err(_) => {
                        std::thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                };
                heard = Instant::now();
                if matches!(packet.body, PTCPBody::Empty) {
                    session.lock().unwrap().receive(packet, Instant::now());
                    continue;
                }
                let (ready, ack, now_counts) = {
                    let mut s = session.lock().unwrap();
                    let ready = s.receive(packet, Instant::now());
                    (ready, s.make(PTCPBody::Empty), (s.recovered, s.lost))
                };
                // Una confirmación perdida la cubre la siguiente.
                let _ = ptcp_send(&socket, &ack);
                if now_counts != counts && reported.elapsed() >= Duration::from_secs(10) {
                    log.info(format!("P2P {serial}: huecos recuperados {}, perdidos {}", now_counts.0, now_counts.1));
                    (reported, counts) = (Instant::now(), now_counts);
                }
                for body in ready {
                    match body {
                        PTCPBody::Status(realm, status) if status == "CONN" => {
                            if let Some(tx) = conn_ready.lock().unwrap().remove(&realm) {
                                let _ = tx.send(true);
                            }
                        }
                        PTCPBody::Status(realm, _) => {
                            channels.lock().unwrap().remove(&realm);
                            conn_ready.lock().unwrap().remove(&realm);
                        }
                        PTCPBody::Payload { realm, data } => {
                            let tx = channels.lock().unwrap().get(&realm).cloned();
                            if let Some(tx) = tx {
                                let _ = tx.send(data);
                            }
                        }
                        _ => {}
                    }
                }
            }
            mark_unhealthy(&healthy);
            // Se sueltan ya las conexiones locales: sin esto cada ffmpeg esperaba su propio
            // tiempo límite antes de reconectar. Y se despierta a las puertas para que cierren.
            channels.lock().unwrap().clear();
            conn_ready.lock().unwrap().clear();
            for port in [rtsp_port, http_port] {
                let _ = std::net::TcpStream::connect(("127.0.0.1", port));
            }
        }).ok();
    }

    // Ping cada 5s: si el hilo de escritura ya murió, este también se detiene.
    {
        let dh_tx = dh_tx.clone();
        let healthy = healthy.clone();
        std::thread::Builder::new().name("p2p-heartbeat".into()).spawn(move || {
            while healthy.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_secs(5));
                if dh_tx.send(PTCPEvent::Heartbeat).is_err() {
                    break;
                }
            }
        }).ok();
    }

    // Una puerta local por cada puerto del equipo.
    for (listener, remote) in [(rtsp, RTSP_PORT), (http, HTTP_PORT)] {
        let (channels, conn_ready, dh_tx) = (channels.clone(), conn_ready.clone(), dh_tx.clone());
        let (healthy, log, serial) = (healthy.clone(), log.clone(), serial.to_string());
        std::thread::Builder::new().name(format!("p2p-accept-{serial}-{remote}")).spawn(move || {
            accept(listener, remote, channels, conn_ready, dh_tx, &healthy);
            log.info(format!("P2P {serial}: puerta del puerto {remote} cerrada"));
        }).ok();
    }

    Ok(Tunnel { ports: Ports { rtsp: rtsp_port, http: http_port }, healthy })
}

/// Acepta conexiones TCP locales y une cada una a un realm del túnel hacia el puerto `remote`.
fn accept(listener: TcpListener, remote: u32, channels: Realms<Vec<u8>>, conn_ready: Realms<bool>, dh_tx: mpsc::Sender<PTCPEvent>, healthy: &AtomicBool) {
    for stream in listener.incoming() {
        if !healthy.load(Ordering::Acquire) {
            break;
        }
        let Ok(stream) = stream else { continue };
        let realm = rand::random::<u32>();
        let (tx_data, rx_data) = mpsc::channel::<Vec<u8>>();
        let (tx_ready, rx_ready) = mpsc::channel::<bool>();
        channels.lock().unwrap().insert(realm, tx_data);
        conn_ready.lock().unwrap().insert(realm, tx_ready);

        if dh_tx.send(PTCPEvent::Connect(realm, remote)).is_err() {
            break;
        }
        // La espera del `CONN` va en el hilo de la conexión: aquí en el
        // accept-loop haría entrar a los canales de uno en uno.
        let (channels, conn_ready, dh_tx) = (channels.clone(), conn_ready.clone(), dh_tx.clone());
        std::thread::Builder::new().name(format!("p2p-conn-r-{realm:08x}")).spawn(move || {
            use std::io::{Read, Write};
            let ready = matches!(rx_ready.recv_timeout(Duration::from_secs(5)), Ok(true));
            let write_half = stream.try_clone().ok().filter(|_| ready);
            let Some(mut write_half) = write_half else {
                channels.lock().unwrap().remove(&realm);
                conn_ready.lock().unwrap().remove(&realm);
                return;
            };

            std::thread::Builder::new().name(format!("p2p-conn-w-{realm:08x}")).spawn(move || {
                for data in rx_data {
                    if write_half.write_all(&data).is_err() {
                        break;
                    }
                }
                // El equipo cerró: sin esto, quien lee (ffmpeg, una petición HTTP) se
                // quedaba esperando más datos con la conexión abierta.
                let _ = write_half.shutdown(std::net::Shutdown::Both);
            }).ok();

            let mut read_half = stream;
            let mut buf = [0u8; 4096];
            loop {
                match read_half.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        let _ = dh_tx.send(PTCPEvent::Disconnect(realm));
                        break;
                    }
                    Ok(n) => {
                        if dh_tx.send(PTCPEvent::Data(realm, buf[..n].to_vec())).is_err() {
                            break;
                        }
                    }
                }
            }
        }).ok();
    }
}

// ---------- Registro de túneles activos y punto de entrada público ----------

type TunnelKey = (String, String, String);

/// Cuánto se espera antes de reintentar el handshake tras un fallo. Sin esto,
/// un NVR con muchos canales golpea la nube de Dahua muchas veces por
/// segundo (una por canal que se reconecta), y esta empieza a responder
/// incompleto (p. ej. un `<Address></Address>` vacío) a todos por igual.
const RETRY_COOLDOWN: Duration = Duration::from_secs(3);

#[derive(Default)]
struct SlotState {
    tunnel: Option<Tunnel>,
    /// Último fallo y cuándo fue: mientras no pase `RETRY_COOLDOWN`, se
    /// devuelve este mismo error sin volver a tocar la red.
    last_failure: Option<(std::time::Instant, String)>,
}

/// Una celda por equipo: su `Mutex` es lo que hace de cola. Todo lo que pide el
/// mismo equipo (un NVR con 16 canales arranca 16 hilos a la vez) se turna aquí
/// en vez de abrir 16 canales P2P a la vez contra la nube y el propio equipo.
type Slot = Mutex<SlotState>;

fn registry() -> &'static Mutex<HashMap<TunnelKey, Arc<Slot>>> {
    static REG: OnceLock<Mutex<HashMap<TunnelKey, Arc<Slot>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Deja listo el túnel para (serial, usuario, clave), reutilizando uno ya
/// abierto y sano; si no hay ninguno, hace el handshake aquí mismo (puede
/// tardar varios segundos: igual que `onvif::resolve_rtsp` resolviendo su
/// SOAP, se llama desde el hilo de reconexión del stream, no desde la UI).
fn ensure_tunnel(serial: &str, username: &str, password: &str, log: &EventLog) -> Result<Ports, String> {
    let key: TunnelKey = (serial.to_string(), username.to_string(), password.to_string());
    // Solo se bloquea el registro lo justo para tomar (o crear) la celda de
    // este equipo; otro equipo no espera por este aunque los dos estén abriendo
    // túnel a la vez.
    let slot = registry().lock().unwrap().entry(key).or_insert_with(|| Arc::new(Mutex::new(SlotState::default()))).clone();
    // Si otro canal del MISMO equipo ya está haciendo el handshake (los 16
    // canales de un NVR pueden arrancar juntos), no se espera aquí bloqueado:
    // el handshake puede tardar bastante, y bloquear a los otros 15 canales
    // todo ese rato es lo que hacía sentir la carga eterna. Se devuelve un
    // aviso rápido; el bucle de reconexión de cada canal ya vuelve a
    // preguntar solo, y para entonces lo normal es que el túnel esté listo.
    let Ok(mut state) = slot.try_lock() else {
        return Err(OPENING.to_string());
    };
    if let Some(t) = &state.tunnel {
        if t.healthy.load(Ordering::Acquire) {
            return Ok(t.ports);
        }
    }
    if let Some((at, _)) = &state.last_failure {
        if at.elapsed() < RETRY_COOLDOWN {
            // El canal que de verdad hizo el intento ya reportó el error real
            // (abajo, en el `Err` de `start_tunnel`); los demás solo esperan
            // en silencio a que pase el margen, sin repetir el mismo aviso
            // 16 veces y sin marcarse a sí mismos como «Sin conexión».
            return Err(OPENING.to_string());
        }
    }
    log.info(format!("P2P {serial}: abriendo túnel…"));
    match open_tunnel(serial, username, password, log) {
        Ok(tunnel) => {
            let ports = tunnel.ports;
            log.info(format!("P2P {serial}: túnel listo en 127.0.0.1:{} (web en :{})", ports.rtsp, ports.http));
            state.tunnel = Some(tunnel);
            state.last_failure = None;
            Ok(ports)
        }
        Err(e) => {
            state.last_failure = Some((std::time::Instant::now(), e.clone()));
            Err(e)
        }
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Mensaje de `resolve_rtsp` cuando otro canal del mismo equipo ya está
/// haciendo el handshake: no es un error real, solo que no ha terminado
/// todavía. `stream::run` lo reconoce para no avisar ni mostrarlo como fallo.
pub const OPENING: &str = "abriendo túnel P2P, reintentando…";

/// Esquemas de las URL que van por el túnel: video (RTSP) y API web (HTTP) del equipo.
pub const RTSP_SCHEME: &str = "dahuap2p://";
pub const HTTP_SCHEME: &str = "dahuap2p+http://";
/// Cuánto espera `resolve_waiting` a que otro termine de abrir el túnel.
const OPEN_WAIT: Duration = Duration::from_secs(45);

pub fn is_p2p(url: &str) -> bool {
    url.starts_with(RTSP_SCHEME) || url.starts_with(HTTP_SCHEME)
}

/// Resuelve una URL `dahuap2p[+http]://usuario:clave@SERIAL/ruta?consulta` a la URL `rtsp://` o
/// `http://` real contra el túnel local, abriéndolo si hace falta.
pub fn resolve(url: &str, log: &EventLog) -> Result<String, String> {
    let (http, rest) = match url.strip_prefix(HTTP_SCHEME) {
        Some(rest) => (true, rest),
        None => (false, url.strip_prefix(RTSP_SCHEME).ok_or("URL sin esquema dahuap2p://")?),
    };
    let (authority, path_and_query) = match rest.split_once('/') {
        Some((a, b)) => (a, format!("/{b}")),
        None => (rest, String::new()),
    };
    let (creds, serial) = match authority.rsplit_once('@') {
        Some((c, s)) => (c, s),
        None => ("", authority),
    };
    if serial.is_empty() {
        return Err("falta el número de serie".into());
    }
    let (user_enc, pass_enc) = creds.split_once(':').unwrap_or(("", ""));
    let (username, password) = (percent_decode(user_enc), percent_decode(pass_enc));

    let ports = ensure_tunnel(serial, &username, &password, log)?;
    let (scheme, port) = if http { ("http", ports.http) } else { ("rtsp", ports.rtsp) };
    let creds_out = if username.is_empty() { String::new() } else { format!("{}:{}@", crate::model::pct(&username), crate::model::pct(&password)) };
    Ok(format!("{scheme}://{creds_out}127.0.0.1:{port}{path_and_query}"))
}

/// `resolve` que, si otro está abriendo el túnel, espera a que termine. Bloquea: fuera de la UI.
pub fn resolve_waiting(url: &str, log: &EventLog, cancelled: impl Fn() -> bool) -> Result<String, String> {
    let (started, mut silences) = (Instant::now(), 0);
    loop {
        match resolve(url, log) {
            // La nube o el relay a veces no contestan y al siguiente intento sí. Solo se
            // insiste en eso, no en un rechazo.
            Err(e) if e.starts_with("esperando") && !cancelled() && silences < 3 => silences += 1,
            Err(e) if e == OPENING && !cancelled() && started.elapsed() < OPEN_WAIT => std::thread::sleep(Duration::from_millis(300)),
            Err(e) if e == OPENING => return Err("No se pudo abrir el túnel P2P".into()),
            other => return other,
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn relay_notice_survives_cloud_reply_from_another_address() {
        let cloud = UdpSocket::bind("127.0.0.1:0").unwrap();
        let agent = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        let dest = client.local_addr().unwrap();
        cloud.send_to(b"HTTP/1.1 200 OK\r\n\r\n", dest).unwrap();
        agent.send_to(b"ready", dest).unwrap();
        assert!(wait_relay_notice(&client, cloud.local_addr().unwrap(), agent.local_addr().unwrap(), Duration::from_secs(1)).unwrap());
    }
    #[test]
    fn relay_notice_reports_cloud_rejection() {
        let cloud = UdpSocket::bind("127.0.0.1:0").unwrap();
        let agent = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        cloud.send_to(b"HTTP/1.1 403 Forbidden\r\n\r\n", client.local_addr().unwrap()).unwrap();
        assert_eq!(wait_relay_notice(&client, cloud.local_addr().unwrap(), agent.local_addr().unwrap(), Duration::from_secs(1)).unwrap_err(), "relay-channel: 403 Forbidden");
    }


    #[test]
    fn relay_sync_retransmits_identical_syn_after_loss() {
        let relay = UdpSocket::bind("127.0.0.1:0").unwrap();
        relay.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client.connect(relay.local_addr().unwrap()).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let server = std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            let (n, _) = relay.recv_from(&mut buf).unwrap();
            let first = buf[..n].to_vec();
            let (n, peer) = relay.recv_from(&mut buf).unwrap();
            assert_eq!(&buf[..n], first);
            let reply = PTCPSession::new().make(PTCPBody::Sync).serialize();
            relay.send_to(&reply, peer).unwrap();
        });
        relay_sync(&client, &mut PTCPSession::new()).unwrap();
        assert_eq!(client.read_timeout().unwrap(), Some(Duration::from_secs(5)));
        server.join().unwrap();
    }

    #[test]
    fn nat_probe_retries_lost_udp_packet_and_ignores_short_response() {
        let device = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client.connect(device.local_addr().unwrap()).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let server = std::thread::spawn(move || {
            let mut buf = [0u8; 128];
            let (_, peer) = device.recv_from(&mut buf).unwrap();
            device.send_to(&[1, 2], peer).unwrap();
            let (_, peer) = device.recv_from(&mut buf).unwrap();
            let mut reply = [0u8; 20];
            reply[8..20].copy_from_slice(b"transaction!");
            device.send_to(&reply, peer).unwrap();
        });
        assert_eq!(nat_probe(&client, b"probe").unwrap(), b"transaction!");
        assert_eq!(client.read_timeout().unwrap(), Some(Duration::from_secs(5)));
        server.join().unwrap();
    }
    use super::*;

    #[test]
    fn encrypts_and_decrypts_local_addr_round_trip() {
        let key = session_key("admin", "clave", "sal123");
        let nonce = 777u32;
        let enc = enc_local_addr(&key, nonce, "127.0.0.1:4000");
        assert_eq!(dec_local_addr(&key, nonce, &enc).unwrap(), "127.0.0.1:4000");
    }

    #[test]
    fn parses_device_info_payload() {
        let key = INFO_KEY;
        let mut buf = br#"{"randsalt":"abc123","rtspport":554}"#.to_vec();
        let mut cipher = <AesOfb as KeyIvInit>::new(key.into(), INFO_IV.into());
        cipher.apply_keystream(&mut buf);
        let b64 = base64::engine::general_purpose::STANDARD.encode(&buf);
        assert_eq!(device_info_randsalt(&b64), Some("abc123".to_string()));
        assert_eq!(device_info_randsalt(""), None);
    }

    #[test]
    fn a_silent_device_is_explained_without_system_error_codes() {
        let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.connect(silent.local_addr().unwrap()).unwrap();
        socket.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        assert_eq!(channel_reply(&socket).err().as_deref(), Some(DEVICE_SILENT));
        let e = ptcp_recv(&socket, "la firma del relay").err().unwrap();
        assert_eq!(e, "esperando la firma del relay: no llegó respuesta a tiempo");
    }

    #[test]
    fn the_working_channel_is_remembered_and_a_network_cut_forgets_nothing() {
        // Equipo antiguo: el autenticado no se entiende y el clásico sí; queda recordado.
        let old = |plain: bool| if plain { Ok(()) } else { Err(UNREADABLE_WITHOUT_SALT.to_string()) };
        assert_eq!(pick_channel(false, true, old), (Ok(()), Some(true)));
        // Ya recordado: va directo al clásico.
        let mut tried = vec![];
        let r = pick_channel(true, true, |plain| {
            tried.push(plain);
            Ok::<(), String>(())
        });
        assert_eq!((r, tried), ((Ok(()), None), vec![true]));
        // Sin red fallan los dos: no se olvida.
        let down = |_: bool| Err::<(), _>(DEVICE_SILENT.to_string());
        assert_eq!(pick_channel(true, true, down), (Err(DEVICE_SILENT.to_string()), None));
        // El equipo se actualizó y ya solo acepta el autenticado.
        let updated = |plain: bool| if plain { Err(DEVICE_SILENT.to_string()) } else { Ok(()) };
        assert_eq!(pick_channel(true, true, updated), (Ok(()), Some(false)));
        // Otros errores (clave mala con el dato presente) y equipos sin credenciales: un solo intento.
        for (creds, error) in [(true, "clave"), (false, DEVICE_SILENT)] {
            let mut n = 0;
            let r = pick_channel(false, creds, |_| {
                n += 1;
                Err::<(), _>(error.to_string())
            });
            assert_eq!((r.0, n), (Err(error.to_string()), 1));
        }
    }

    #[test]
    fn parses_flat_xml_body() {
        let m = parse_xml_flat("<body><US>1.2.3.4:8800</US><Token>abc</Token></body>");
        assert_eq!(m.get("body/US"), Some(&"1.2.3.4:8800".to_string()));
        assert_eq!(m.get("body/Token"), Some(&"abc".to_string()));
    }

    /// El fallo real contra el NVR: la respuesta de `/online/relay` venía con
    /// una declaración `<?xml ...?>` delante del `<body>`. El analizador la
    /// trataba como una etiqueta más (sin cierre a su medida, quedaba apilada
    /// para siempre), así que el campo real acababa guardado como
    /// `"?xml ...?/body/Address"` en vez de `"body/Address"`, y `field()`
    /// nunca lo encontraba.
    #[test]
    fn skips_xml_declaration_and_comments() {
        let m = parse_xml_flat("<?xml version=\"1.0\" encoding=\"UTF-8\"?><body><Address>163.181.148.31:8900</Address></body>");
        assert_eq!(m.get("body/Address"), Some(&"163.181.148.31:8900".to_string()));
        assert_eq!(m.len(), 1, "no debe quedar nada apilado bajo la clave de la declaración");

        let m2 = parse_xml_flat("<body><!-- nota --><Address>1.2.3.4:1</Address></body>");
        assert_eq!(m2.get("body/Address"), Some(&"1.2.3.4:1".to_string()));
    }

    #[test]
    fn parses_dh_response_with_and_without_body() {
        let r = parse_dh_response("HTTP/1.1 200 OK\r\nCSeq: 1\r\n\r\n<body><US>a</US></body>").unwrap();
        assert_eq!(r.code, 200);
        assert_eq!(r.cseq, Some(1));
        assert_eq!(r.body.unwrap().get("body/US"), Some(&"a".to_string()));
        let r2 = parse_dh_response("HTTP/1.1 403 Forbidden\r\nCSeq: 1\r\n\r\n").unwrap();
        assert_eq!(r2.code, 403);
        assert!(r2.body.is_none());
    }

    /// Reproduce lo visto en vivo: un NVR con muchos canales deja en la cola del
    /// socket la respuesta rezagada de una petición anterior (p. ej. de
    /// `online/p2psrv`, con `body/US`); al pedir `online/relay` justo después,
    /// ese rezagado llega primero y no tiene `body/Address`. El filtro por CSeq
    /// debe descartarlo y seguir leyendo hasta la respuesta real.
    #[test]
    fn stale_response_with_different_cseq_is_discarded() {
        let stale = parse_dh_response("HTTP/1.1 200 OK\r\nCSeq: 2\r\n\r\n<body><US>1.2.3.4:8800</US></body>").unwrap();
        let real = parse_dh_response("HTTP/1.1 200 OK\r\nCSeq: 3\r\n\r\n<body><Address>5.6.7.8:8900</Address></body>").unwrap();
        let expected_cseq = 3;
        assert!(stale.cseq.is_some_and(|c| c != expected_cseq), "el rezagado no debe pasar el filtro");
        assert!(real.cseq.is_none_or(|c| c == expected_cseq), "la respuesta real sí debe pasar el filtro");
        assert_eq!(real.body.unwrap().get("body/Address"), Some(&"5.6.7.8:8900".to_string()));
    }

    #[test]
    fn ptcp_body_roundtrip() {
        let p = PTCPBody::Payload { realm: 0xdead_beef, data: vec![1, 2, 3] };
        let bytes = p.serialize();
        match PTCPBody::parse(&bytes).unwrap() {
            PTCPBody::Payload { realm, data } => {
                assert_eq!(realm, 0xdead_beef);
                assert_eq!(data, vec![1, 2, 3]);
            }
            _ => panic!("tipo incorrecto"),
        }
        let bind = PTCPBody::Bind(5, 554);
        match PTCPBody::parse(&bind.serialize()).unwrap() {
            PTCPBody::Bind(realm, port) => assert_eq!((realm, port), (5, 554)),
            _ => panic!("tipo incorrecto"),
        }
    }

    #[test]
    fn session_dedups_retransmissions_and_handles_wraparound() {
        let mut s = PTCPSession::new();
        let pkt = |lmid: u32, sent: u32, body: PTCPBody| PTCPPacket { sent, recv: 0, pid: 0, lmid, rmid: 0, body, duplicate: false };

        let a = s.accept(pkt(1, 0, PTCPBody::Heartbeat));
        assert!(!a.duplicate);
        let b = s.accept(pkt(1, 0, PTCPBody::Heartbeat));
        assert!(b.duplicate, "mismo lmid y cuerpo: retransmisión");

        let mut s2 = PTCPSession::new();
        s2.recv = u32::MAX - 5;
        let wrapped = s2.accept(pkt(2, u32::MAX - 3, PTCPBody::Heartbeat));
        assert!(!wrapped.duplicate);
        assert_eq!(s2.recv, 8); // (MAX-3)+12 da la vuelta a 8
    }

    #[test]
    fn tunnel_delivers_in_order_and_only_acks_contiguous_data() {
        let t0 = Instant::now();
        let mut s = PTCPSession::new();
        s.recv = u32::MAX - 12; // la secuencia da la vuelta por el camino
        let base = s.recv;
        // Tres payloads de 1 byte: 13 octetos de secuencia cada uno.
        let pkt = |n: u32| PTCPPacket { sent: base.wrapping_add(13 * n), recv: 0, pid: 0, lmid: n, rmid: 0, body: PTCPBody::Payload { realm: 1, data: vec![n as u8] }, duplicate: false };
        let ids = |bodies: Vec<PTCPBody>| bodies.into_iter().map(|b| b.serialize()[12]).collect::<Vec<_>>();

        assert_eq!(ids(s.receive(pkt(0), t0)), [0]);
        assert!(s.receive(pkt(2), t0).is_empty(), "adelantado: se retiene");
        assert_eq!(s.recv, base.wrapping_add(13), "no se confirma por encima del hueco");
        assert_eq!(ids(s.receive(pkt(1), t0)), [1, 2]);
        assert!(s.receive(pkt(1), t0).is_empty(), "repetido");
        assert_eq!((s.recovered, s.lost), (1, 0));
        // Si no lo reenvían, se salta el hueco.
        assert!(s.receive(pkt(4), t0).is_empty());
        assert_eq!(ids(s.receive(pkt(5), t0 + GAP_TIMEOUT)), [4, 5]);
        assert_eq!(s.lost, 1);
    }

    #[test]
    fn resolve_rejects_other_schemes() {
        let log = EventLog::default();
        assert!(resolve("rtsp://127.0.0.1/x", &log).is_err());
        assert!(is_p2p("dahuap2p+http://S/x") && is_p2p("dahuap2p://S/x") && !is_p2p("http://S/x"));
    }

    #[test]
    fn percent_decode_roundtrips_pct() {
        assert_eq!(percent_decode(&crate::model::pct("a=b@c")), "a=b@c");
    }
}
