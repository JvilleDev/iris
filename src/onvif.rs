//! Resolución ONVIF → URL RTSP (GetCapabilities / GetProfiles / GetStreamUri con
//! WS-UsernameToken). Sustituye al esquema `onvif://` que antes resolvía go2rtc.

use crate::rtsp::{auth_header, parse_url, ParsedUrl};
use base64::Engine;
use sha1::{Digest, Sha1};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// Fecha/hora UTC ISO-8601 sin depender de chrono.
pub fn iso_utc(t: SystemTime) -> String {
    let secs = t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil_from_days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn security_header(user: &str, pass: &str) -> String {
    if user.is_empty() {
        return String::new();
    }
    let b64 = base64::engine::general_purpose::STANDARD;
    let nonce = uuid::Uuid::new_v4().into_bytes();
    let created = iso_utc(SystemTime::now());
    let mut h = Sha1::new();
    h.update(nonce);
    h.update(created.as_bytes());
    h.update(pass.as_bytes());
    let digest = b64.encode(h.finalize());
    format!(
        r#"<s:Header><Security s:mustUnderstand="1" xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-secext-1.0.xsd"><UsernameToken><Username>{user}</Username><Password Type="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-username-token-profile-1.0#PasswordDigest">{digest}</Password><Nonce EncodingType="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-soap-message-security-1.0#Base64Binary">{}</Nonce><Created xmlns="http://docs.oasis-open.org/wss/2004/01/oasis-200401-wss-wssecurity-utility-1.0.xsd">{created}</Created></UsernameToken></Security></s:Header>"#,
        b64.encode(nonce)
    )
}

/// Llamada SOAP. Primero solo con autenticación HTTP (Digest/Basic), que es lo que aceptan la
/// mayoría de equipos (Dahua, Imou…); si el dispositivo responde «NotAuthorized», se reintenta con
/// WS-UsernameToken (algunos equipos lo exigen, otros lo rechazan si su reloj está desajustado).
pub fn soap(url: &str, user: &str, pass: &str, body: &str) -> Result<String, String> {
    match soap_once(url, user, pass, body, false) {
        Err(e) if e.contains("rechazadas") && !user.is_empty() => soap_once(url, user, pass, body, true),
        other => other,
    }
}

fn soap_once(url: &str, user: &str, pass: &str, body: &str, wsse: bool) -> Result<String, String> {
    let env = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://www.w3.org/2003/05/soap-envelope">{}<s:Body xmlns:tds="http://www.onvif.org/ver10/device/wsdl" xmlns:trt="http://www.onvif.org/ver10/media/wsdl" xmlns:tt="http://www.onvif.org/ver10/schema">{body}</s:Body></s:Envelope>"#,
        if wsse { security_header(user, pass) } else { String::new() }
    );
    let a = agent();
    let post = |auth: Option<String>| {
        let mut r = a.post(url).header("Content-Type", "application/soap+xml; charset=utf-8");
        if let Some(h) = auth {
            r = r.header("Authorization", &h);
        }
        r.send(env.as_str())
    };
    let mut resp = post(None).map_err(|e| e.to_string())?;
    if resp.status().as_u16() == 401 && !user.is_empty() {
        let www = resp.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let path = url.splitn(4, '/').nth(3).map(|p| format!("/{p}")).unwrap_or("/".into());
        if let Some(h) = auth_header(&www, user, pass, "POST", &path) {
            resp = post(Some(h)).map_err(|e| e.to_string())?;
        }
    }
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if std::env::var_os("IRIS_DEBUG").is_some() {
        eprintln!("[onvif] wsse={wsse} HTTP {status}: {}", text.chars().take(400).collect::<String>());
    }
    if status == 401 {
        return Err("credenciales rechazadas (401)".into());
    }
    if text.contains("NotAuthorized") || text.contains("Sender not Authorized") {
        return Err("credenciales rechazadas".into());
    }
    Ok(text)
}

/// Contenido del primer elemento `<…:Tag>valor</…:Tag>` (ignora el prefijo de namespace).
pub fn tag_text(xml: &str, tag: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = xml[from..].find(tag) {
        let at = from + i;
        let before = xml[..at].chars().last();
        let after = &xml[at + tag.len()..];
        if matches!(before, Some('<') | Some(':')) && after.starts_with('>') {
            let end = after.find("</")?;
            return Some(after[1..end].trim().to_string());
        }
        from = at + tag.len();
    }
    None
}

/// Tokens de perfil (`<trt:Profiles token="…">`).
pub fn profile_tokens(xml: &str) -> Vec<String> {
    let mut out = vec![];
    for (i, _) in xml.match_indices("Profiles ") {
        let tag_end = xml[i..].find('>').map(|e| i + e).unwrap_or(xml.len());
        let tag = &xml[i..tag_end];
        if let Some(t) = tag.find("token=\"") {
            let rest = &tag[t + 7..];
            if let Some(q) = rest.find('"') {
                out.push(rest[..q].to_string());
            }
        }
    }
    out
}

fn inject_creds(rtsp: &str, user: &str, pass: &str) -> String {
    if user.is_empty() {
        return rtsp.to_string();
    }
    match rtsp.strip_prefix("rtsp://") {
        Some(rest) if !rest.split('/').next().unwrap_or("").contains('@') => {
            format!("rtsp://{}:{}@{rest}", crate::model::pct(user), crate::model::pct(pass))
        }
        _ => rtsp.to_string(),
    }
}

/// `onvif://user:pass@host:port?subtype=MediaProfileXXXXX` → `rtsp://user:pass@camera/...`
pub fn resolve_rtsp(url: &str) -> Result<String, String> {
    let p: ParsedUrl = parse_url(url).ok_or("URL ONVIF inválida")?;
    let wanted = p.path.split("subtype=").nth(1).unwrap_or("").to_string();
    let device = format!("http://{}:{}/onvif/device_service", p.host, p.port);

    // 1) Dirección del servicio Media (si no responde, se usa el de dispositivo).
    let media = soap(&device, &p.user, &p.pass, "<tds:GetCapabilities><tds:Category>Media</tds:Category></tds:GetCapabilities>")
        .ok()
        .and_then(|x| tag_text(&x, "XAddr"))
        .unwrap_or_else(|| device.clone());

    // 2) Perfiles.
    let profiles = soap(&media, &p.user, &p.pass, "<trt:GetProfiles/>")?;
    let tokens = profile_tokens(&profiles);
    if tokens.is_empty() {
        return Err("la cámara no devolvió perfiles de video".into());
    }
    let token = if tokens.contains(&wanted) {
        wanted
    } else if wanted.ends_with('1') {
        tokens.last().cloned().unwrap()
    } else {
        tokens[0].clone()
    };

    // 3) URI RTSP.
    let body = format!(
        "<trt:GetStreamUri><trt:StreamSetup><tt:Stream>RTP-Unicast</tt:Stream><tt:Transport><tt:Protocol>RTSP</tt:Protocol></tt:Transport></trt:StreamSetup><trt:ProfileToken>{token}</trt:ProfileToken></trt:GetStreamUri>"
    );
    let resp = soap(&media, &p.user, &p.pass, &body)?;
    let uri = tag_text(&resp, "Uri").ok_or("respuesta GetStreamUri sin URI")?;
    Ok(inject_creds(&uri.replace("&amp;", "&"), &p.user, &p.pass))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_date() {
        assert_eq!(iso_utc(UNIX_EPOCH + Duration::from_secs(1_700_000_000)), "2023-11-14T22:13:20Z");
    }

    #[test]
    fn xml_helpers() {
        let x = r#"<trt:GetProfilesResponse><trt:Profiles fixed="true" token="Profile_1"><tt:Name>a</tt:Name><tt:VideoSourceConfiguration token="vsc"/></trt:Profiles><trt:Profiles token="Profile_2"/></trt:GetProfilesResponse>"#;
        assert_eq!(profile_tokens(x), vec!["Profile_1", "Profile_2"]);
        assert_eq!(tag_text("<a><tt:Uri>rtsp://x/y?a=1&amp;b=2</tt:Uri></a>", "Uri").unwrap(), "rtsp://x/y?a=1&amp;b=2");
        assert_eq!(inject_creds("rtsp://h/p", "u", "p w"), "rtsp://u:p%20w@h/p");
    }
}
