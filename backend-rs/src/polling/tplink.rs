//! TP-Link Easy Smart switches via their HTTP web UI (raw TCP, single-write requests).

use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{anyhow, bail};
use dashmap::DashMap;
use regex::Regex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

use super::types::*;

static STATUS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^HTTP/[\d.]+ (\d+)").unwrap());
static COOKIE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)Set-Cookie:\s*(H_P_SSID=[^;\r\n]+)").unwrap());
static LOGON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"logonInfo\s*=\s*new\s+Array\s*\(\s*(\d+)").unwrap());
static MAX_PORT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"var\s+max_port_num\s*=\s*(\d+)").unwrap());

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// The web UI's pages are a few KB
const MAX_RESPONSE: u64 = 1024 * 1024;

#[derive(Default)]
pub struct TpLinkPoller {
    sessions: DashMap<Uuid, String>,
}

async fn raw_http(host: &str, port: u16, method: &str, path: &str, body: Option<&str>, cookie: Option<&str>) -> anyhow::Result<(u16, String, Option<String>)> {
    tokio::time::timeout(REQUEST_TIMEOUT, raw_http_inner(host, port, method, path, body, cookie))
        .await
        .map_err(|_| anyhow!("Connection to {host}:{port} timed out"))?
}

async fn raw_http_inner(host: &str, port: u16, method: &str, path: &str, body: Option<&str>, cookie: Option<&str>) -> anyhow::Result<(u16, String, Option<String>)> {
    let mut s = TcpStream::connect((host, port)).await?;
    let mut req = format!("{method} {path} HTTP/1.0\r\nHost: {host}:{port}\r\n");
    if let Some(c) = cookie {
        req.push_str(&format!("Cookie: {c}\r\n"));
    }
    if let Some(b) = body {
        req.push_str("Content-Type: application/x-www-form-urlencoded\r\n");
        req.push_str(&format!("Content-Length: {}\r\n", b.len()));
    }
    req.push_str("\r\n");
    if let Some(b) = body {
        req.push_str(b);
    }
    s.write_all(req.as_bytes()).await?;
    let mut buf = vec![];
    s.take(MAX_RESPONSE).read_to_end(&mut buf).await?;
    let raw = String::from_utf8_lossy(&buf).into_owned();
    let status = STATUS_RE.captures(&raw).and_then(|c| c[1].parse().ok()).unwrap_or(200);
    let cookie = COOKIE_RE.captures(&raw).map(|c| c[1].to_string());
    let body = match raw.find("\r\n\r\n") {
        Some(i) => raw[i + 4..].to_string(),
        None => raw,
    };
    Ok((status, body, cookie))
}

fn js_string_array(html: &str, field: &str) -> Option<String> {
    let re = Regex::new(&format!(r#"{field}:\s*\[\s*"([^"]*)"\s*\]"#)).ok()?;
    re.captures(html).map(|c| c[1].to_string())
}

fn js_int_array(html: &str, field: &str) -> Vec<i32> {
    let Ok(re) = Regex::new(&format!(r"{field}:\s*\[([^\]]+)\]")) else { return vec![] };
    match re.captures(html) {
        Some(c) => c[1].split(',').map(|s| s.trim().parse().unwrap_or(0)).collect(),
        None => vec![],
    }
}

impl TpLinkPoller {
    pub fn dispose_connection(&self, id: Uuid) {
        self.sessions.remove(&id);
    }

    async fn ensure_session(&self, id: Uuid, host: &str, port: u16, user: &str, pass: &str) -> anyhow::Result<String> {
        if let Some(c) = self.sessions.get(&id) {
            return Ok(c.clone());
        }
        let form = format!("username={}&password={}&logon=Login", urlencoding::encode(user), urlencoding::encode(pass));
        let (status, body, cookie) = raw_http(host, port, "POST", "/logon.cgi", Some(&form), None).await?;
        if status != 200 {
            bail!("TP-Link login returned HTTP {status}");
        }
        if let Some(c) = LOGON_RE.captures(&body)
            && &c[1] != "0"
        {
            bail!("TP-Link login failed (error code {})", &c[1]);
        }
        let cookie = cookie.unwrap_or_default();
        self.sessions.insert(id, cookie.clone());
        Ok(cookie)
    }

    async fn get_page(host: &str, port: u16, path: &str, cookie: &str) -> anyhow::Result<String> {
        let (status, body, _) = raw_http(host, port, "GET", path, None, Some(cookie)).await?;
        if status != 200 {
            bail!("TP-Link GET {path} returned HTTP {status}");
        }
        Ok(body)
    }

    pub async fn poll(&self, ctx: &DevicePollContext<'_>) -> anyhow::Result<DevicePollResult> {
        let d = ctx.device;
        let port = d.port as u16;
        let mut cookie = self.ensure_session(d.id, &d.host, port, &d.username, &ctx.password).await?;
        let mut sys = Self::get_page(&d.host, port, "/SystemInfoRpm.htm", &cookie).await?;
        if sys.contains("logon.cgi") || sys.contains("logonInfo") {
            self.sessions.remove(&d.id);
            cookie = self.ensure_session(d.id, &d.host, port, &d.username, &ctx.password).await?;
            sys = Self::get_page(&d.host, port, "/SystemInfoRpm.htm", &cookie).await?;
        }
        let ports_html = Self::get_page(&d.host, port, "/PortSettingRpm.htm", &cookie).await?;
        let count = MAX_PORT_RE.captures(&ports_html).and_then(|c| c[1].parse().ok()).unwrap_or(5).min(super::swos::MAX_PORTS);
        let _states = js_int_array(&ports_html, "state");
        let mut lan = CiSet::new();
        for i in 0..count {
            lan.insert(&format!("Port {}", i + 1));
        }
        let mut own = CiSet::new();
        if let Some(ip) = js_string_array(&sys, "ipStr") {
            own.insert(&ip);
        }
        Ok(DevicePollResult {
            model: js_string_array(&sys, "hardwareStr"),
            firmware_version: js_string_array(&sys, "firmwareStr"),
            mac_address: js_string_array(&sys, "macStr"),
            lan_interfaces: lan,
            own_ip_addresses: own,
            ..Default::default()
        })
    }
}
