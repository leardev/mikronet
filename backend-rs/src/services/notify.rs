//! Push notification services for alerts: ntfy, Gotify and Pushover.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{Value, json};

use super::alerts::{AlertEvent, build_plain_body, http_failure, permanent};

/// The Pushover API, unless a test points the alert service elsewhere.
pub const PUSHOVER_API: &str = "https://api.pushover.net";
/// The public ntfy server, used when no server is entered.
pub const NTFY_DEFAULT_URL: &str = "https://ntfy.sh";
/// The address MikroNet is reached at: messages link to the alert's details there.
pub const PUBLIC_URL: &str = "alert.publicUrl";

/// Server address settings, and the secrets that are only sent to the server they were entered for.
/// The ntfy topic counts too: on a shared server, whoever knows it can read the messages.
const SERVER_SECRETS: &[(&str, &[&str])] = &[
    ("alert.ntfy.url", &["alert.ntfy.topic", "alert.ntfy.token", "alert.ntfy.password"]),
    ("alert.gotify.url", &["alert.gotify.token"]),
];

/// Settings that hold an address MikroNet sends to or links to.
const URL_KEYS: &[&str] = &["alert.ntfy.url", "alert.gotify.url", PUBLIC_URL];

/// Client for these services: short timeout and no redirects, which could carry a token to another server.
/// Never falls back to a default client, which would follow redirects.
fn client() -> anyhow::Result<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(concat!("MikroNet/", env!("CARGO_PKG_VERSION")))
                .build()
                .ok()
        })
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("Could not start the HTTP client for push notifications"))
}

fn get<'a>(s: &'a HashMap<String, String>, key: &str) -> Option<&'a str> {
    s.get(key).map(|v| v.trim()).filter(|v| !v.is_empty())
}

/// A server address without its trailing slash; ntfy falls back to the public server.
fn server(s: &HashMap<String, String>, key: &str) -> Option<String> {
    let url = get(s, key).or((key == "alert.ntfy.url").then_some(NTFY_DEFAULT_URL))?;
    Some(url.trim_end_matches('/').to_string())
}

/// A field with an invalid value: the setting's key and a message for the person who entered it.
#[derive(Debug, PartialEq, Eq)]
pub struct FieldError {
    pub field: &'static str,
    pub message: &'static str,
}

/// Checks the values of these services' settings that are about to be saved.
pub fn validate(changes: &HashMap<String, String>) -> Result<(), FieldError> {
    for key in URL_KEYS {
        let Some(v) = changes.get(*key).map(|v| v.trim()).filter(|v| !v.is_empty()) else { continue };
        let ok = reqwest::Url::parse(v)
            .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some() && u.username().is_empty() && u.password().is_none());
        if !ok {
            return Err(FieldError { field: key, message: "Enter an address that starts with http:// or https://, without a user name or password in it." });
        }
    }
    if let Some(topic) = changes.get("alert.ntfy.topic").map(|t| t.trim()).filter(|t| !t.is_empty())
        && !(topic.len() <= 64 && topic.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
    {
        return Err(FieldError { field: "alert.ntfy.topic", message: "Use up to 64 letters, digits, - or _ for the topic." });
    }
    Ok(())
}

/// The first stored secret that going from the settings `old` to `new` would send to another server than the
/// one it was entered for. `reentered` tells the secrets that are entered (or removed) along with the change.
pub fn moved_secret(old: &HashMap<String, String>, new: &HashMap<String, String>, reentered: impl Fn(&str) -> bool) -> Option<&'static str> {
    for (url_key, secrets) in SERVER_SECRETS {
        // Without a server (Gotify cleared) the secrets go nowhere
        let Some(new_server) = server(new, url_key) else { continue };
        if server(old, url_key).is_some_and(|o| o.eq_ignore_ascii_case(&new_server)) {
            continue;
        }
        if let Some(secret) = secrets.iter().find(|k| get(old, k).is_some() && !reentered(k)) {
            return Some(secret);
        }
    }
    None
}

/// "ntfy" or "Gotify", for a secret from [`moved_secret`].
pub fn service_of(secret: &str) -> &'static str {
    if secret.starts_with("alert.gotify.") { "Gotify" } else { "ntfy" }
}

/// What a secret from [`moved_secret`] is called in the settings form.
pub fn secret_label(secret: &str) -> &'static str {
    match secret {
        "alert.ntfy.topic" => "topic",
        "alert.ntfy.password" => "password",
        _ => "token",
    }
}

/// ntfy priority, 1 (min) to 5 (max/urgent).
pub fn ntfy_priority(severity: &str) -> u8 {
    match severity {
        "critical" => 5,
        "warning" => 4,
        "success" => 2,
        _ => 3,
    }
}

/// ntfy tag, shown as an emoji in front of the title.
fn ntfy_tag(severity: &str) -> &'static str {
    match severity {
        "critical" => "rotating_light",
        "warning" => "warning",
        "success" => "white_check_mark",
        _ => "information_source",
    }
}

/// Gotify priority, 0 to 10; the apps notify with sound from 4 and stand out from 8.
pub fn gotify_priority(severity: &str) -> u8 {
    match severity {
        "critical" => 8,
        "warning" => 5,
        "success" => 2,
        _ => 3,
    }
}

/// Pushover priority, -2 to 2. Emergency (2, repeated until acknowledged) only for critical alerts and only
/// when chosen.
pub fn pushover_priority(severity: &str, emergency: bool) -> i8 {
    match severity {
        "critical" if emergency => 2,
        "critical" => 1,
        "warning" => 0,
        _ => -1,
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let mut t: String = s.chars().take(max_chars.saturating_sub(1)).collect();
    t.push('…');
    t
}

/// Like `truncate`, for limits in bytes (ntfy): cut at a character boundary, with room for the '…'.
fn truncate_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes.saturating_sub('…'.len_utf8());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

/// Link to the page with the event's details, when the address MikroNet is reached at is set.
pub(crate) fn details_url(evt: &AlertEvent, s: &HashMap<String, String>) -> Option<String> {
    get(s, PUBLIC_URL).map(|u| format!("{}{}", u.trim_end_matches('/'), evt.path()))
}

pub fn ntfy_payload(evt: &AlertEvent, s: &HashMap<String, String>) -> anyhow::Result<Value> {
    let topic = get(s, "alert.ntfy.topic").ok_or_else(|| permanent("ntfy topic not configured"))?;
    let severity = evt.severity();
    let mut body = json!({
        "topic": topic,
        "title": truncate(&evt.display_title(), 250),
        "message": truncate_bytes(&build_plain_body(evt), 4096),
        "priority": ntfy_priority(severity),
        "tags": [ntfy_tag(severity)],
    });
    if let Some(url) = details_url(evt, s) {
        body["click"] = json!(url);
    }
    Ok(body)
}

pub fn gotify_payload(evt: &AlertEvent, s: &HashMap<String, String>) -> Value {
    let mut body = json!({
        "title": truncate(&evt.display_title(), 250),
        "message": truncate(&build_plain_body(evt), 4000),
        "priority": gotify_priority(evt.severity()),
    });
    if let Some(url) = details_url(evt, s) {
        body["extras"] = json!({ "client::notification": { "click": { "url": url } } });
    }
    body
}

pub fn pushover_payload(evt: &AlertEvent, s: &HashMap<String, String>) -> anyhow::Result<Value> {
    let token = get(s, "alert.pushover.appToken").ok_or_else(|| permanent("Pushover application token not configured"))?;
    let user = get(s, "alert.pushover.userKey").ok_or_else(|| permanent("Pushover user key not configured"))?;
    let priority = pushover_priority(evt.severity(), get(s, "alert.pushover.emergency") == Some("true"));
    let mut body = json!({
        "token": token,
        "user": user,
        "title": truncate(&evt.display_title(), 250),
        "message": truncate(&build_plain_body(evt), 1024),
        "priority": priority,
    });
    if priority == 2 {
        // Repeated every 5 minutes for at most an hour, until someone acknowledges it
        body["retry"] = json!(300);
        body["expire"] = json!(3600);
    }
    if let Some(device) = get(s, "alert.pushover.device") {
        body["device"] = json!(device);
    }
    if let Some(url) = details_url(evt, s).filter(|u| u.len() <= 512) {
        body["url"] = json!(url);
        body["url_title"] = json!("Show details");
    }
    Ok(body)
}

/// Sends `evt` through one of these services; `pushover_api` is the Pushover API's base URL.
pub async fn send(channel: &str, evt: &AlertEvent, s: &HashMap<String, String>, pushover_api: &str) -> anyhow::Result<()> {
    match channel {
        "Ntfy" => {
            let url = server(s, "alert.ntfy.url").unwrap_or_default();
            let mut req = client()?.post(&url).json(&ntfy_payload(evt, s)?);
            if let Some(token) = get(s, "alert.ntfy.token") {
                req = req.bearer_auth(token);
            } else if let Some(user) = get(s, "alert.ntfy.username") {
                req = req.basic_auth(user, get(s, "alert.ntfy.password"));
            }
            post(req, "ntfy").await
        }
        "Gotify" => {
            let url = server(s, "alert.gotify.url").ok_or_else(|| permanent("Gotify server not configured"))?;
            let token = get(s, "alert.gotify.token").ok_or_else(|| permanent("Gotify application token not configured"))?;
            post(client()?.post(format!("{url}/message")).header("X-Gotify-Key", token).json(&gotify_payload(evt, s)), "Gotify").await
        }
        "Pushover" => {
            let body = pushover_payload(evt, s)?;
            post(client()?.post(format!("{}/1/messages.json", pushover_api.trim_end_matches('/'))).json(&body), "Pushover").await
        }
        _ => Ok(()),
    }
}

async fn post(req: reqwest::RequestBuilder, service: &str) -> anyhow::Result<()> {
    // The error is shown to viewers: keep addresses out of it
    let resp = req.send().await.map_err(reqwest::Error::without_url)?;
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    if status.is_redirection() {
        return Err(permanent(format!("{service} answered with a redirect ({}). Enter the server's final address.", status.as_u16())));
    }
    let body: String = resp.text().await.unwrap_or_default().trim().chars().take(200).collect();
    Err(http_failure(status, format!("{service} error ({}): {body}", status.as_u16())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn event(event_type: &'static str, target: &str, details: Option<&str>) -> AlertEvent {
        AlertEvent {
            event_type,
            message: "Core Router stopped responding".into(),
            target_id: Some(target.into()),
            timestamp: chrono::Utc::now(),
            details: details.map(str::to_string),
            title: None,
            level: None,
            link: None,
        }
    }

    #[test]
    fn priorities_follow_severity() {
        assert_eq!(["critical", "warning", "info", "success"].map(ntfy_priority), [5, 4, 3, 2]);
        assert_eq!(["critical", "warning", "info", "success"].map(gotify_priority), [8, 5, 3, 2]);
        assert_eq!(["critical", "warning", "info", "success"].map(|s| pushover_priority(s, false)), [1, 0, -1, -1]);
        // Emergency only when chosen, and only for critical alerts
        assert_eq!(["critical", "warning", "info", "success"].map(|s| pushover_priority(s, true)), [2, 0, -1, -1]);
    }

    #[test]
    fn ntfy_payload_has_topic_priority_tag_and_link() {
        let s = settings(&[("alert.ntfy.topic", "mikronet-alerts"), (PUBLIC_URL, "https://mikronet.example.org/")]);
        let e = event("DeviceOffline", "d", Some("Last seen 10:00"));
        let p = ntfy_payload(&e, &s).unwrap();
        assert_eq!(p["topic"], "mikronet-alerts");
        assert_eq!(p["title"], "Device Offline");
        assert_eq!(p["message"], "Core Router stopped responding\n\nLast seen 10:00");
        assert_eq!(p["priority"], 5);
        assert_eq!(p["tags"], json!(["rotating_light"]));
        // The link opens the problem the alert is about
        assert_eq!(p["click"], format!("https://mikronet.example.org/problems?key=device%3Ad&at={}", e.timestamp.timestamp()));
        // A recovery is low priority, and without the address there is no link
        let p = ntfy_payload(&event("InternetDown", "internet:recovery", None), &settings(&[("alert.ntfy.topic", "t")])).unwrap();
        assert_eq!((p["priority"].as_u64(), p.get("click")), (Some(2), None));
        assert!(ntfy_payload(&event("DeviceOffline", "d", None), &settings(&[])).unwrap_err().to_string().contains("topic not configured"));
    }

    #[test]
    fn gotify_payload_links_through_extras() {
        let p = gotify_payload(&event("NewClient", "client:AA:BB", None), &settings(&[(PUBLIC_URL, "http://10.0.0.5:8080")]));
        assert_eq!(p["priority"], 3);
        assert_eq!(p["extras"]["client::notification"]["click"]["url"], "http://10.0.0.5:8080/clients?q=AA%3ABB");
        assert!(gotify_payload(&event("NewClient", "c", None), &settings(&[])).get("extras").is_none());
    }

    #[test]
    fn pushover_payload_emergency_needs_retry_and_expire() {
        let base = [("alert.pushover.appToken", "app"), ("alert.pushover.userKey", "user")];
        let p = pushover_payload(&event("DeviceOffline", "d", None), &settings(&base)).unwrap();
        assert_eq!((p["token"].as_str(), p["user"].as_str(), p["priority"].as_i64()), (Some("app"), Some("user"), Some(1)));
        assert!(p.get("retry").is_none() && p.get("device").is_none() && p.get("url").is_none());

        let s = settings(&[base[0], base[1], ("alert.pushover.emergency", "true"), ("alert.pushover.device", "phone"), (PUBLIC_URL, "https://m.example.org")]);
        let mut e = event("DeviceOffline", "d", None);
        e.link = Some("/security?incident=7".into());
        let p = pushover_payload(&e, &s).unwrap();
        assert_eq!((p["priority"].as_i64(), p["retry"].as_i64(), p["expire"].as_i64()), (Some(2), Some(300), Some(3600)));
        assert_eq!((p["device"].as_str(), p["url"].as_str()), (Some("phone"), Some("https://m.example.org/security?incident=7")));
        // Warnings never become emergencies
        assert_eq!(pushover_payload(&event("HighCpu", "d", None), &s).unwrap()["priority"], 0);

        assert!(pushover_payload(&event("DeviceOffline", "d", None), &settings(&base[..1])).unwrap_err().to_string().contains("user key"));
    }

    #[test]
    fn long_messages_are_cut_to_the_service_limit() {
        let mut e = event("DeviceOffline", "d", None);
        e.message = "x".repeat(5000);
        let s = settings(&[("alert.pushover.appToken", "a"), ("alert.pushover.userKey", "u"), ("alert.ntfy.topic", "t")]);
        assert_eq!(pushover_payload(&e, &s).unwrap()["message"].as_str().unwrap().chars().count(), 1024);
        let ntfy = ntfy_payload(&e, &s).unwrap()["message"].as_str().unwrap().to_string();
        assert!(ntfy.len() <= 4096 && ntfy.ends_with('…'));
        // ntfy's limit is in bytes: multi-byte text is cut at a character boundary, under the limit
        e.message = "ü".repeat(3000);
        let ntfy = ntfy_payload(&e, &s).unwrap()["message"].as_str().unwrap().to_string();
        assert!(ntfy.len() <= 4096 && ntfy.len() > 4090 && ntfy.ends_with('…'));
    }

    #[test]
    fn validate_refuses_bad_addresses_and_topics() {
        assert!(validate(&settings(&[("alert.ntfy.url", "https://ntfy.example.org"), ("alert.gotify.url", ""), ("alert.ntfy.topic", "home_alerts-1")])).is_ok());
        for (key, bad) in [
            ("alert.ntfy.url", "ftp://ntfy.example.org"),
            ("alert.gotify.url", "gotify.local"),
            ("alert.gotify.url", "https://user:pw@gotify.local"),
            (PUBLIC_URL, "javascript:alert(1)"),
            ("alert.ntfy.topic", "with space"),
            ("alert.ntfy.topic", "a/b"),
        ] {
            assert_eq!(validate(&settings(&[(key, bad)])).unwrap_err().field, key, "{bad}");
        }
    }

    #[test]
    fn secrets_stay_with_their_server() {
        let moved_secret = |old: &HashMap<String, String>, changes: HashMap<String, String>| {
            let mut new = old.clone();
            new.extend(changes.clone());
            super::moved_secret(old, &new, |k| changes.contains_key(k))
        };
        let old = settings(&[("alert.ntfy.topic", "t"), ("alert.ntfy.token", "tk"), ("alert.gotify.url", "https://g.example.org"), ("alert.gotify.token", "g")]);
        // The public ntfy server is the default: entering it is no change
        assert_eq!(moved_secret(&old, settings(&[("alert.ntfy.url", "https://ntfy.sh/")])), None);
        assert_eq!(moved_secret(&old, settings(&[("alert.ntfy.url", "https://evil.example.net")])), Some("alert.ntfy.topic"));
        assert_eq!(moved_secret(&old, settings(&[("alert.ntfy.url", "https://n.example.net"), ("alert.ntfy.topic", "t")])), Some("alert.ntfy.token"));
        assert_eq!(moved_secret(&old, settings(&[("alert.ntfy.url", "https://n.example.net"), ("alert.ntfy.topic", "t"), ("alert.ntfy.token", "")])), None);
        assert_eq!(moved_secret(&old, settings(&[("alert.gotify.url", "https://G.example.org/")])), None);
        assert_eq!(moved_secret(&old, settings(&[("alert.gotify.url", "")])), None);
        assert_eq!(moved_secret(&old, settings(&[("alert.gotify.url", "https://evil.example.net")])), Some("alert.gotify.token"));
        assert_eq!(moved_secret(&old, settings(&[("alert.gotify.url", "https://x.example.org"), ("alert.gotify.token", "new")])), None);
    }
}
