//! SwitchOS and TP-Link switches, which are read from their web pages, against a simulated one.

use std::collections::HashMap;
use std::sync::Arc;

use md5::{Digest, Md5};
use mikrotik_network::api::devices::load_device;
use mikrotik_network::polling::service::PollingService;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

use crate::common::TestApp;

/// A web server that hands every request (its head and body as one text) to `answer`, which writes the whole reply.
async fn web(answer: impl Fn(&str) -> String + Send + Sync + 'static) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let answer = Arc::new(answer);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let answer = answer.clone();
            tokio::spawn(async move {
                let mut request = vec![];
                let mut buf = [0u8; 4096];
                loop {
                    let text = String::from_utf8_lossy(&request).into_owned();
                    let length = text.lines().find_map(|l| l.strip_prefix("Content-Length: ")).and_then(|l| l.parse::<usize>().ok()).unwrap_or(0);
                    if text.split_once("\r\n\r\n").is_some_and(|(_, body)| body.len() >= length) {
                        let _ = socket.write_all(answer(&text).as_bytes()).await;
                        return;
                    }
                    match socket.read(&mut buf).await {
                        Ok(n) if n > 0 => request.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
            });
        }
    });
    port
}

fn page(status: &str, header: &str, body: &str) -> String {
    format!("HTTP/1.1 {status}\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

async fn poll(app: &TestApp, kind: &str, port: u16, password: &str) -> Value {
    let device = json!({ "name": "Switch", "host": "127.0.0.1", "port": port, "username": "admin", "password": password, "deviceType": kind, "pollingIntervalSeconds": 1 });
    let id: Uuid = app.post("/api/v1/devices", device).await.json()["id"].as_str().unwrap().parse().unwrap();
    for poll in PollingService::start_device_polls(&app.ctx).await.unwrap() {
        poll.await.unwrap();
    }
    assert!(load_device(&app.ctx, id).await.unwrap().is_some());
    app.get(&format!("/api/v1/devices/{id}")).await.ok()
}

fn md5(s: String) -> String {
    hex::encode(Md5::digest(s.as_bytes()))
}

/// SwOS with the user "admin" and the password "secret".
async fn swos(qop: &'static str) -> u16 {
    web(move |request| {
        let path = request.split(' ').nth(1).unwrap();
        let ask = format!("WWW-Authenticate: Digest realm=\"SwOS\", nonce=\"abc\"{}\r\n", if qop.is_empty() { String::new() } else { format!(", qop=\"{qop}\"") });
        let Some((_, digest)) = request.split_once("uthorization: Digest ") else { return page("401 Unauthorized", &ask, "") };
        let given: HashMap<&str, &str> =
            digest.lines().next().unwrap().split(", ").filter_map(|p| p.split_once('=')).map(|(k, v)| (k, v.trim_matches('"'))).collect();
        let (ha1, ha2) = (md5("admin:SwOS:secret".into()), md5(format!("GET:{path}")));
        let expected = if qop.is_empty() { md5(format!("{ha1}:abc:{ha2}")) } else { md5(format!("{ha1}:abc:{}:{}:auth:{ha2}", given["nc"], given["cnonce"])) };
        if given["response"] != expected {
            return page("401 Unauthorized", &ask, "");
        }
        match path {
            "/sys.b" => page("200 OK", "", "{upt:0x2710,mac:'744d2820005f',sid:'414243',brd:'4353533332362d3234472d32532b',ver:'322e3138',ip:0x0564080a}"),
            // Three ports, of which the first and the last (SFP) have a link; only the first has a name
            "/link.b" => page("200 OK", "", "{prt:0x03,sfp:0x01,sfpo:0x02,lnk:0x05,nm:['55706c696e6b','','']}"),
            "/stats.b" => page("200 OK", "", "{rb:[0x01,0x02,0x03],tb:[0x01,0x02,0x03]}"),
            "/!dhost.b" => page("200 OK", "", "[{adr:'aabbcc000001',prt:0x00},{adr:'aabbcc000002',prt:0x02},{adr:'744d2820005f',prt:0x01}]"),
            _ => page("404 Not Found", "", ""),
        }
    })
    .await
}

#[tokio::test]
async fn a_switchos_switch_is_read_after_a_digest_login() {
    for qop in ["auth", ""] {
        let app = TestApp::new().await;
        let d = poll(&app, "SwitchOsSwitch", swos(qop).await, "secret").await;
        assert_eq!((&d["status"], &d["lastError"]), (&json!("Online"), &Value::Null), "qop {qop:?}");
        assert_eq!((&d["model"], &d["firmwareVersion"], &d["serialNumber"]), (&json!("CSS326-24G-2S+"), &json!("2.18"), &json!("ABC")));
        assert_eq!((&d["macAddress"], &d["uptimeSeconds"]), (&json!("74:4D:28:20:00:5F"), &json!(100)));
    }
}

#[tokio::test]
async fn a_switch_that_refuses_the_password_is_not_online() {
    let app = TestApp::new().await;
    let d = poll(&app, "SwitchOsSwitch", swos("auth").await, "wrong").await;
    assert_ne!(d["status"], "Online");
    assert!(d["lastError"].as_str().unwrap().contains("authentication failed"), "{d}");
}

/// A TP-Link switch whose first session has already ended when the pages are read.
async fn tplink() -> u16 {
    let logins = std::sync::atomic::AtomicUsize::new(0);
    web(move |request| {
        let path = request.split(' ').nth(1).unwrap();
        if path == "/logon.cgi" {
            if !request.ends_with("username=admin&password=s%26cret&logon=Login") {
                return page("200 OK", "", "var logonInfo = new Array(1,0,0);");
            }
            let n = logins.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return page("200 OK", &format!("Set-Cookie: H_P_SSID=s{n}; PATH=/\r\n"), "var logonInfo = new Array(0,0,0);");
        }
        if !request.contains("Cookie: H_P_SSID=s1\r\n") {
            return page("200 OK", "", "<form action=\"/logon.cgi\">");
        }
        match path {
            "/SystemInfoRpm.htm" => page(
                "200 OK",
                "",
                "var info_ds = { macStr:[\"98:DA:C4:00:00:01\"], ipStr:[\"10.9.0.4\"], firmwareStr:[\"1.0.0 Build 20230218\"], hardwareStr:[\"TL-SG108E 6.0\"] };",
            ),
            "/PortSettingRpm.htm" => page("200 OK", "", "var max_port_num = 8; var all_info = { state:[1,1,1,1,1,1,1,1] };"),
            _ => page("404 Not Found", "", ""),
        }
    })
    .await
}

#[tokio::test]
async fn a_tplink_switch_is_read_and_logged_in_again_when_the_session_ended() {
    let app = TestApp::new().await;
    let d = poll(&app, "TpLinkSwitch", tplink().await, "s&cret").await;
    assert_eq!((&d["status"], &d["lastError"]), (&json!("Online"), &Value::Null));
    assert_eq!((&d["model"], &d["firmwareVersion"], &d["macAddress"]), (&json!("TL-SG108E 6.0"), &json!("1.0.0 Build 20230218"), &json!("98:DA:C4:00:00:01")));

    let app = TestApp::new().await;
    let d = poll(&app, "TpLinkSwitch", tplink().await, "wrong").await;
    assert_ne!(d["status"], "Online");
    assert!(d["lastError"].as_str().unwrap().contains("login failed"), "{d}");
}
