//! Configuration from the same environment variables the .NET backend reads.

#[derive(Debug, Clone)]
pub struct Config {
    pub connection_string: String,
    pub listen: String,
    pub geoip_mmdb_path: Option<String>,
    /// Set in the environment, it wins over a token saved in Settings (see `settings::TokenSource`).
    pub geoip_token: Option<String>,
    pub abusech_auth_key: Option<String>,
    pub dpapi_keys_path: String,
    pub ids_rules_file: Option<String>,
    pub test_jwt_key: Option<String>,
    pub cors_origins: Vec<String>,
    /// Peers whose `X-Real-IP` header names the client (the nginx frontend).
    pub trusted_proxies: Vec<ipnet::IpNet>,
    pub seed_demo_data: bool,
    pub dns_syslog_port: u16,
    pub disable_background: bool,
    /// Let a settings export include device passwords and alert secrets while sign-in is off. Off by
    /// default: without sign-in anyone on the network can call the export.
    pub export_secrets_without_sign_in: bool,
    /// Serve Prometheus metrics at /metrics (to a signed-in viewer, e.g. with an API key). Off by default.
    pub metrics_enabled: bool,
    pub build: crate::version::BuildInfo,
    /// Base URL of the GitHub API; tests use a local one.
    pub github_api: String,
}

/// Comma-separated networks or single addresses; entries that are neither are reported and skipped.
fn parse_networks(v: &str) -> Vec<ipnet::IpNet> {
    v.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let net = p.parse::<ipnet::IpNet>().ok().or_else(|| p.parse::<std::net::IpAddr>().ok().map(Into::into));
            if net.is_none() {
                tracing::warn!("TRUSTED_PROXIES: '{p}' is not a network or address");
            }
            net
        })
        .collect()
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

/// The first of `keys` that is set. A token goes into a download URL, so one that isn't letters and
/// digits is reported (without its value) and ignored, as the web UI would refuse it.
fn env_token(keys: &[&str]) -> Option<String> {
    let (key, value) = keys.iter().find_map(|k| env(k).map(|v| (*k, v.trim().to_string())).filter(|(_, v)| !v.is_empty()))?;
    if crate::services::settings::is_valid_token(&value) {
        return Some(value);
    }
    tracing::warn!("{key} is ignored: a token has only letters and digits");
    None
}

impl Config {
    pub fn from_env() -> Self {
        let listen = env("LISTEN_ADDR")
            .or_else(|| {
                env("ASPNETCORE_URLS").map(|u| {
                    let first = u.split(';').next().unwrap_or("").to_string();
                    let port = first.rsplit(':').next().unwrap_or("8080").trim_end_matches('/').to_string();
                    format!("0.0.0.0:{port}")
                })
            })
            .unwrap_or_else(|| "0.0.0.0:8080".into());
        let mut cors: Vec<String> = (0..10).filter_map(|i| env(&format!("Cors__Origins__{i}"))).collect();
        if cors.is_empty() {
            cors.push(env("CORS_ORIGIN").unwrap_or_else(|| "http://localhost:5173".into()));
        }
        Config {
            connection_string: env("ConnectionStrings__DefaultConnection").or_else(|| env("DATABASE_URL")).unwrap_or_else(|| {
                "Host=localhost;Port=5432;Database=mikrotik_network;Username=postgres;Password=postgres".into()
            }),
            listen,
            geoip_mmdb_path: env("GeoIp__MmdbPath").or_else(|| Some("/data/geoip/ipinfo_lite.mmdb".into())),
            geoip_token: env_token(&["GeoIp__Token", "IPINFO_TOKEN"]),
            abusech_auth_key: env_token(&["Ids__AbuseChAuthKey", "ABUSECH_AUTH_KEY"]),
            dpapi_keys_path: env("DPAPI_KEYS_PATH").unwrap_or_else(|| "keys".into()),
            ids_rules_file: env("Ids__RulesFile"),
            test_jwt_key: env("TestJwtKey").or_else(|| env("TEST_JWT_KEY")),
            cors_origins: cors,
            trusted_proxies: env("TRUSTED_PROXIES").map(|v| parse_networks(&v)).unwrap_or_default(),
            seed_demo_data: env("SEED_DEMO_DATA").is_some_and(|v| v.eq_ignore_ascii_case("true")),
            dns_syslog_port: env("DNS_SYSLOG_PORT").and_then(|p| p.parse().ok()).unwrap_or(5353),
            disable_background: env("DISABLE_BACKGROUND_SERVICES").is_some_and(|v| v.eq_ignore_ascii_case("true")),
            export_secrets_without_sign_in: env("EXPORT_SECRETS_WITHOUT_SIGN_IN").is_some_and(|v| v.eq_ignore_ascii_case("true")),
            metrics_enabled: env("METRICS_ENABLED").is_some_and(|v| v.eq_ignore_ascii_case("true")),
            build: crate::version::BuildInfo::new(env("GIT_HASH").as_deref(), env("BASE_VERSION").as_deref()),
            github_api: crate::services::updates::GITHUB_API.into(),
        }
    }

    pub fn is_test_mode(&self) -> bool {
        self.test_jwt_key.is_some()
    }
}
