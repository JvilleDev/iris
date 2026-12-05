//! Cliente RTSP mínimo (solo DESCRIBE, para sondear canales) y autenticación Digest/Basic.

use md5::{Digest, Md5};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;

pub struct ParsedUrl {
    pub user: String,
    pub pass: String,
    pub host: String,
    pub port: u16,
    /// Ruta + query, con `/` inicial.
    pub path: String,
}

impl ParsedUrl {
    pub fn without_creds(&self) -> String {
        format!("rtsp://{}:{}{}", self.host, self.port, self.path)
    }
}

pub fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_url(url: &str) -> Option<ParsedUrl> {
    let rest = url.strip_prefix("rtsp://").or_else(|| url.strip_prefix("onvif://"))?;
    let (auth, path) = match rest.find(|c| c == '/' || c == '?') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let path = if path.starts_with('?') { format!("/{path}") } else { path.to_string() };
    let (cred, hostport) = match auth.rfind('@') {
        Some(i) => (&auth[..i], &auth[i + 1..]),
        None => ("", auth),
    };
    let (user, pass) = cred.split_once(':').unwrap_or((cred, ""));
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (h, p.parse().ok()?),
        _ => (hostport, 554),
    };
    Some(ParsedUrl { user: pct_decode(user), pass: pct_decode(pass), host: host.to_string(), port, path })
}

fn md5_hex(s: &str) -> String {
    hex::encode(Md5::digest(s.as_bytes()))
}

/// Construye la cabecera `Authorization` a partir de un `WWW-Authenticate` (Digest MD5 o Basic).
pub fn auth_header(www_auth: &str, user: &str, pass: &str, method: &str, uri: &str) -> Option<String> {
    let lower = www_auth.to_ascii_lowercase();
    if lower.starts_with("basic") {
        use base64::Engine;
        return Some(format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))));
    }
    if !lower.starts_with("digest") {
        return None;
    }
    let params = &www_auth[6..];
    let get = |key: &str| -> Option<String> {
        let pat = format!("{key}=");
        let idx = params.to_ascii_lowercase().find(&pat)?;
        let rest = &params[idx + pat.len()..];
        if let Some(q) = rest.strip_prefix('"') {
            Some(q[..q.find('"')?].to_string())
        } else {
            Some(rest[..rest.find(',').unwrap_or(rest.len())].trim().to_string())
        }
    };
    let realm = get("realm")?;
    let nonce = get("nonce")?;
    let opaque = get("opaque");
    let qop_auth = get("qop").map(|q| q.split(',').any(|x| x.trim() == "auth")).unwrap_or(false);
    let ha1 = md5_hex(&format!("{user}:{realm}:{pass}"));
    let ha2 = md5_hex(&format!("{method}:{uri}"));
    let mut h = format!("Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{uri}\"");
    if qop_auth {
        let nc = "00000001";
        let cnonce = md5_hex(&uuid::Uuid::new_v4().to_string())[..16].to_string();
        let resp = md5_hex(&format!("{ha1}:{nonce}:{nc}:{cnonce}:auth:{ha2}"));
        h.push_str(&format!(", response=\"{resp}\", qop=auth, nc={nc}, cnonce=\"{cnonce}\""));
    } else {
        h.push_str(&format!(", response=\"{}\"", md5_hex(&format!("{ha1}:{nonce}:{ha2}"))));
    }
    if let Some(o) = opaque {
        h.push_str(&format!(", opaque=\"{o}\""));
    }
    Some(h)
}

fn describe(p: &ParsedUrl, auth: Option<&str>, timeout: Duration) -> std::io::Result<(u16, String)> {
    let addr = (p.host.as_str(), p.port).to_socket_addrs()?.next().ok_or_else(|| std::io::Error::other("sin dirección"))?;
    let mut s = TcpStream::connect_timeout(&addr, timeout)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    let mut req = format!("DESCRIBE {} RTSP/1.0\r\nCSeq: 1\r\nAccept: application/sdp\r\nUser-Agent: iris\r\n", p.without_creds());
    if let Some(a) = auth {
        req.push_str(&format!("Authorization: {a}\r\n"));
    }
    req.push_str("\r\n");
    s.write_all(req.as_bytes())?;
    let mut buf = vec![0u8; 8192];
    let mut data = Vec::new();
    while !data.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = s.read(&mut buf)?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        if data.len() > 64 * 1024 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&data).into_owned();
    let status = text.lines().next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
    Ok((status, text))
}

/// `true` si la URL RTSP responde 200 a DESCRIBE (con autenticación si hace falta).
#[cfg(test)]
pub fn probe(url: &str) -> bool {
    status(url) == Some(200)
}

/// Código con el que el equipo contesta a DESCRIBE (ya autenticado si lo pide); `None` si no
/// hay conexión o lo que contesta no es RTSP.
pub fn status(url: &str) -> Option<u16> {
    let p = parse_url(url)?;
    let t = Duration::from_secs(4);
    let answered = match describe(&p, None, t) {
        Ok((401, text)) => {
            let www = text
                .lines()
                .filter(|l| l.to_ascii_lowercase().starts_with("www-authenticate:"))
                .map(|l| l[17..].trim().to_string())
                .find(|l| l.to_ascii_lowercase().starts_with("digest"))
                .or_else(|| {
                    text.lines().find(|l| l.to_ascii_lowercase().starts_with("www-authenticate:")).map(|l| l[17..].trim().to_string())
                });
            match www.and_then(|w| auth_header(&w, &p.user, &p.pass, "DESCRIBE", &p.without_creds())) {
                Some(h) => describe(&p, Some(&h), t),
                None => Ok((401, text)),
            }
        }
        other => other,
    };
    answered.ok().map(|(code, _)| code).filter(|code| *code != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_urls() {
        let p = parse_url("rtsp://admin:p%40ss@10.0.0.5:8554/cam/realmonitor?channel=1&subtype=1").unwrap();
        assert_eq!((p.user.as_str(), p.pass.as_str(), p.host.as_str(), p.port), ("admin", "p@ss", "10.0.0.5", 8554));
        assert_eq!(p.path, "/cam/realmonitor?channel=1&subtype=1");
        let p = parse_url("onvif://u:p@h:8000?subtype=MediaProfile00001").unwrap();
        assert_eq!(p.path, "/?subtype=MediaProfile00001");
        assert_eq!(parse_url("rtsp://h").unwrap().port, 554);
    }

    #[test]
    fn digest_rfc2617_example() {
        // Sin qop: response = md5(HA1:nonce:HA2)
        let h = auth_header(r#"Digest realm="testrealm@host.com", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093""#, "Mufasa", "Circle Of Life", "GET", "/dir/index.html").unwrap();
        assert!(h.contains("response=\"670fd8c2df070c60b045671b8b24ff02\""), "{h}");
    }
}
