//! Test harness: a freshly migrated TimescaleDB database per test and the real router on top of it.
//!
//! `TEST_DATABASE_URL` points at a Postgres server with the TimescaleDB extension, as an ADO-style
//! connection string without a database, e.g. `Host=localhost;Port=5432;Username=postgres;Password=postgres`
//! (`backend-rs/build.sh test` starts one). The schema is migrated once into a template database (kept
//! on the server until the migrations change); every test gets its own copy, dropped in the background
//! after the test. A server can be reused across runs and shared by several runs at once.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use mikrotik_network::config::Config;
use mikrotik_network::state::{AppCtx, AppState};
use serde_json::Value;
use sqlx::{Connection, PgConnection, PgPool};
use tokio::sync::OnceCell;
use tower::ServiceExt;
use uuid::Uuid;

const TEST_JWT_KEY: &str = "integration-test-signing-key-mikrotik-network";

static TEMPLATE: OnceCell<String> = OnceCell::const_new();

fn server() -> String {
    std::env::var("TEST_DATABASE_URL").expect(
        "TEST_DATABASE_URL is not set: these tests need a TimescaleDB server (backend-rs/build.sh test starts one)",
    )
}

fn conn_str(database: &str) -> String {
    format!("{};Database={database}", server().trim_end_matches(';'))
}

/// Outcome of the one-time reachability check, shared by all tests of this run.
static SERVER: OnceCell<Result<(), String>> = OnceCell::const_new();

/// The server address without credentials, for error messages.
fn server_for_display() -> String {
    server().split(';').filter(|p| !p.trim().to_ascii_lowercase().starts_with("password")).collect::<Vec<_>>().join(";")
}

async fn try_admin() -> Result<PgConnection, String> {
    let opts = mikrotik_network::db::connect_options(&conn_str("postgres")).map_err(|e| e.to_string())?;
    // A dropped packet would otherwise hang until the OS gives up on the TCP connect
    match tokio::time::timeout(std::time::Duration::from_secs(5), PgConnection::connect_with(&opts)).await {
        Ok(Ok(c)) => Ok(c),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("connect timed out after 5 s".into()),
    }
}

async fn admin() -> PgConnection {
    // Waits once per run for a server that is still starting (CI service containers); when it never
    // comes up, every test fails at once with the reason instead of each waiting a minute
    let ready = SERVER
        .get_or_init(|| async {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
            loop {
                match try_admin().await {
                    Ok(c) => {
                        let _ = c.close().await;
                        return Ok(());
                    }
                    Err(e) if std::time::Instant::now() < deadline => {
                        eprintln!("waiting for the test database server ({}): {e}", server_for_display());
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                    Err(e) => return Err(format!("test database server {} unreachable for 90 s: {e}", server_for_display())),
                }
            }
        })
        .await;
    if let Err(e) = ready {
        panic!("{e}");
    }
    // Reachable: a failure now is transient (server busy), so retry briefly
    let mut last = String::new();
    for _ in 0..10 {
        match try_admin().await {
            Ok(c) => return c,
            Err(e) => last = e,
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    panic!("connect to the test database server {}: {last}", server_for_display());
}

async fn exec(conn: &mut PgConnection, sql: &str) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned())).execute(conn).await.map(|_| ())
}

/// The migrated template database. Its name carries a hash of the migrations, so a server that is
/// reused across runs keeps the template until the schema changes, and stale ones are dropped.
async fn template() -> &'static str {
    TEMPLATE
        .get_or_init(|| async {
            use sha2::{Digest, Sha256};
            let mut h = Sha256::new();
            for (id, script) in mikrotik_network::migrations_list::MIGRATIONS {
                h.update(id.as_bytes());
                h.update(script.as_bytes());
            }
            let name = format!("mn_test_tpl_{}", &hex::encode(h.finalize())[..16]);
            let mut c = admin().await;
            // Serializes test processes sharing a server
            exec(&mut c, "SELECT pg_advisory_lock(7234002)").await.unwrap();
            let existing: Vec<String> =
                sqlx::query_scalar("SELECT datname::text FROM pg_database WHERE datname LIKE 'mn_test_tpl_%'").fetch_all(&mut c).await.unwrap();
            for stale in existing.iter().filter(|d| **d != name) {
                let _ = exec(&mut c, &format!(r#"ALTER DATABASE "{stale}" IS_TEMPLATE false"#)).await;
                let _ = exec(&mut c, &format!(r#"DROP DATABASE IF EXISTS "{stale}" WITH (FORCE)"#)).await;
            }
            sweep_abandoned(&mut c).await;
            if !existing.contains(&name) {
                // Built under a temporary name, so an interrupted run never leaves a half-migrated template
                let building = format!("{name}_building");
                exec(&mut c, &format!(r#"DROP DATABASE IF EXISTS "{building}" WITH (FORCE)"#)).await.unwrap();
                exec(&mut c, &format!(r#"CREATE DATABASE "{building}""#)).await.unwrap();
                mikrotik_network::db::migrate(&conn_str(&building)).await.expect("migrate the template database");
                // TimescaleDB's scheduler keeps a connection to every database with the extension, which
                // blocks copying it; a template that refuses connections gets none
                exec(&mut c, &format!(r#"ALTER DATABASE "{building}" WITH ALLOW_CONNECTIONS false"#)).await.unwrap();
                let end_sessions = format!("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{building}' AND pid <> pg_backend_pid()");
                let rename = format!(r#"ALTER DATABASE "{building}" RENAME TO "{name}""#);
                exec(&mut c, &end_sessions).await.unwrap();
                // A scheduler that was just starting can turn up once more
                let mut attempts = 1;
                while let Err(e) = exec(&mut c, &rename).await {
                    assert!(attempts < 5, "rename the template database: {e}");
                    attempts += 1;
                    exec(&mut c, &end_sessions).await.unwrap();
                }
                exec(&mut c, &format!(r#"ALTER DATABASE "{name}" IS_TEMPLATE true"#)).await.unwrap();
            }
            let _ = exec(&mut c, "SELECT pg_advisory_unlock(7234002)").await;
            let _ = c.close().await;
            name
        })
        .await
}

/// Identifies this test process in database names; see [`hold_run_lock`].
static RUN_ID: std::sync::LazyLock<u32> = std::sync::LazyLock::new(rand::random);
static RUN_LOCK: OnceCell<()> = OnceCell::const_new();
const RUN_LOCK_CLASS: i32 = 7234100;

/// Holds an advisory lock on `RUN_ID` for as long as this process lives (a connection parked on its own
/// thread), so a later run can tell the databases of crashed or finished runs from live ones.
async fn hold_run_lock() {
    RUN_LOCK
        .get_or_init(|| async {
            let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
            std::thread::spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
                rt.block_on(async {
                    let mut c = admin().await;
                    sqlx::query("SELECT pg_advisory_lock($1, $2)")
                        .bind(RUN_LOCK_CLASS)
                        .bind(*RUN_ID as i32)
                        .execute(&mut c)
                        .await
                        .unwrap();
                    let _ = ready_tx.send(());
                    std::future::pending::<()>().await;
                });
            });
            ready_rx.await.expect("take the test run lock");
        })
        .await;
}

/// Drops the test databases of runs that no longer hold their run lock (killed, or exited before the
/// background cleanup of their last tests finished).
async fn sweep_abandoned(c: &mut PgConnection) {
    let names: Vec<String> =
        sqlx::query_scalar("SELECT datname::text FROM pg_database WHERE datname ~ '^mn_test_[0-9a-f]{8}_'").fetch_all(&mut *c).await.unwrap();
    for name in names {
        let Ok(run) = u32::from_str_radix(&name["mn_test_".len().."mn_test_".len() + 8], 16) else { continue };
        if run == *RUN_ID {
            continue;
        }
        let free: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1, $2)")
            .bind(RUN_LOCK_CLASS)
            .bind(run as i32)
            .fetch_one(&mut *c)
            .await
            .unwrap();
        if free {
            let _ = sqlx::query("SELECT pg_advisory_unlock($1, $2)").bind(RUN_LOCK_CLASS).bind(run as i32).execute(&mut *c).await;
            let _ = exec(c, &format!(r#"DROP DATABASE IF EXISTS "{name}" WITH (FORCE)"#)).await;
        }
    }
}

/// A migrated database of its own, dropped in the background when this value goes out of scope.
pub struct TestDb {
    pub name: String,
    pool: Option<PgPool>,
}

impl TestDb {
    pub async fn new() -> TestDb {
        let template = template().await;
        hold_run_lock().await;
        let name = format!("mn_test_{:08x}_{}", *RUN_ID, Uuid::new_v4().simple());
        let mut c = admin().await;
        let mut attempt = 0;
        loop {
            match exec(&mut c, &format!(r#"CREATE DATABASE "{name}" TEMPLATE "{template}""#)).await {
                Ok(()) => break,
                // "source database is being accessed by other users": a connection is still closing
                Err(e) if attempt < 50 && e.as_database_error().and_then(|d| d.code()).as_deref() == Some("55006") => {
                    attempt += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                Err(e) => panic!("create test database: {e}"),
            }
        }
        let _ = c.close().await;
        let pool = mikrotik_network::db::connect(&conn_str(&name), 8).await.expect("connect to the test database");
        TestDb { name, pool: Some(pool) }
    }

    /// An empty database without the schema, for testing the migration runner itself.
    pub async fn empty() -> TestDb {
        hold_run_lock().await;
        let name = format!("mn_test_{:08x}_{}", *RUN_ID, Uuid::new_v4().simple());
        let mut c = admin().await;
        exec(&mut c, &format!(r#"CREATE DATABASE "{name}""#)).await.expect("create test database");
        let _ = c.close().await;
        let pool = mikrotik_network::db::connect(&conn_str(&name), 2).await.expect("connect to the test database");
        TestDb { name, pool: Some(pool) }
    }

    pub fn pool(&self) -> &PgPool {
        self.pool.as_ref().unwrap()
    }

    pub fn conn_str(&self) -> String {
        conn_str(&self.name)
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        let name = std::mem::take(&mut self.name);
        drop(self.pool.take());
        // Tasks the test spawned still hold pool connections until its runtime shuts down, which happens
        // after this destructor returns, so the database is dropped from a detached thread once its
        // connections are gone. Whatever a process leaves behind, the next run sweeps.
        std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async {
                let mut c = admin().await;
                for _ in 0..500 {
                    let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM pg_stat_activity WHERE datname = $1")
                        .bind(&name)
                        .fetch_one(&mut c)
                        .await
                        .unwrap_or(0);
                    if open == 0 {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                }
                let _ = exec(&mut c, &format!(r#"DROP DATABASE IF EXISTS "{name}" WITH (FORCE)"#)).await;
                let _ = c.close().await;
            });
        });
    }
}

pub fn test_config(db_name: &str) -> Config {
    Config {
        connection_string: conn_str(db_name),
        listen: "127.0.0.1:0".into(),
        geoip_mmdb_path: Some("/nonexistent/ipinfo_lite.mmdb".into()),
        geoip_token: None,
        abusech_auth_key: None,
        dpapi_keys_path: std::env::temp_dir().join(format!("mn-test-keys-{db_name}")).to_string_lossy().into_owned(),
        ids_rules_file: None,
        test_jwt_key: Some(TEST_JWT_KEY.into()),
        cors_origins: vec!["http://localhost:5173".into()],
        trusted_proxies: vec![],
        seed_demo_data: false,
        dns_syslog_port: 0,
        disable_background: true,
        export_secrets_without_sign_in: false,
        metrics_enabled: false,
        build: Default::default(),
        // Never the real one
        github_api: "http://127.0.0.1:1".into(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum As {
    Admin,
    Viewer,
    Anonymous,
}

/// The application with its router, without background services.
pub struct TestApp {
    pub ctx: AppCtx,
    pub db: PgPool,
    router: Router,
    pub admin_token: String,
    viewer_token: String,
    // Last, so the database outlives the pools above when dropped
    _test_db: TestDb,
}

pub struct Resp {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("response is not JSON ({e}): {} {}", self.status, self.text()))
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn content_type(&self) -> String {
        self.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string()
    }

    /// Asserts the status and returns the JSON body.
    #[track_caller]
    pub fn ok(&self) -> Value {
        assert_eq!(self.status, StatusCode::OK, "body: {}", self.text());
        self.json()
    }
}

impl TestApp {
    pub async fn new() -> TestApp {
        Self::with_config_and_tokens(|_| {}).await
    }

    /// An app with a changed configuration and the usual admin and viewer tokens.
    pub async fn with_config_and_tokens(change: impl FnOnce(&mut Config)) -> TestApp {
        Self::with_config(change).await.with_tokens().await
    }

    /// An app with services replaced by the test's own and the usual tokens.
    pub async fn with_state_and_tokens(replace: impl FnOnce(&mut AppState)) -> TestApp {
        Self::with_state(|_| {}, replace).await.with_tokens().await
    }

    async fn with_tokens(self) -> TestApp {
        let mut app = self;
        app.admin_token = app.token("test-admin", "admin").await;
        app.viewer_token = app.token("test-viewer", "viewer").await;
        app
    }

    /// An app with a changed configuration and no tokens (e.g. without the test issuer: bootstrap mode).
    pub async fn with_config(change: impl FnOnce(&mut Config)) -> TestApp {
        Self::with_state(change, |_| {}).await
    }

    /// As [`Self::with_config`], with services replaced by the test's own.
    pub async fn with_state(change: impl FnOnce(&mut Config), replace: impl FnOnce(&mut AppState)) -> TestApp {
        // As server::run does: reqwest and rustls take their crypto from this provider
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let test_db = TestDb::new().await;
        let mut config = test_config(&test_db.name);
        change(&mut config);
        let icons = mikrotik_network::services::geoip::IconService::from_json(
            mikrotik_network::services::classifier::EMBEDDED_SIGNATURES,
        );
        let mut ctx = mikrotik_network::server::build_state(config, test_db.pool().clone(), icons).await.expect("build state");
        replace(std::sync::Arc::get_mut(&mut ctx).expect("nothing else uses the state yet"));
        let router = mikrotik_network::server::build_router(ctx.clone());
        TestApp {
            db: test_db.pool().clone(),
            ctx,
            router,
            admin_token: String::new(),
            viewer_token: String::new(),
            _test_db: test_db,
        }
    }

    /// A JWT from the test-token endpoint for any user name and role.
    pub async fn token(&self, username: &str, role: &str) -> String {
        let r = self
            .request(Method::POST, "/api/v1/auth/test-token", Some(serde_json::json!({ "username": username, "role": role })), As::Anonymous)
            .await;
        r.ok()["token"].as_str().unwrap().to_string()
    }

    pub async fn request(&self, method: Method, path: &str, body: Option<Value>, who: As) -> Resp {
        let token = match who {
            As::Admin => Some(self.admin_token.as_str()),
            As::Viewer => Some(self.viewer_token.as_str()),
            As::Anonymous => None,
        };
        self.request_with(method, path, body, token).await
    }

    /// A JWT signed with the test key carrying exactly these claims (e.g. an expired one), which the
    /// test-token endpoint can't issue.
    pub fn signed_token(&self, claims: Value) -> String {
        let key = jsonwebtoken::EncodingKey::from_secret(&mikrotik_network::auth::padded_test_key(TEST_JWT_KEY)).unwrap();
        jsonwebtoken::encode(&jsonwebtoken::Header::default(), &claims, &key).unwrap()
    }

    /// A GET whose response body is left open, for streams that never end on their own.
    pub async fn open_stream(&self, path: &str, who: As) -> (StatusCode, HeaderMap, Body) {
        let token = match who {
            As::Admin => Some(self.admin_token.as_str()),
            As::Viewer => Some(self.viewer_token.as_str()),
            As::Anonymous => None,
        };
        self.open_stream_with(path, token).await
    }

    /// [`Self::open_stream`] with an explicit bearer token (or none).
    pub async fn open_stream_with(&self, path: &str, token: Option<&str>) -> (StatusCode, HeaderMap, Body) {
        let mut b = Request::builder().method(Method::GET).uri(path);
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
        }
        let mut req = b.body(Body::empty()).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
        let res = self.router.clone().oneshot(req).await.unwrap();
        (res.status(), res.headers().clone(), res.into_body())
    }

    /// An anonymous POST whose body arrives bit by bit; only the status, since a refusal doesn't wait for the body.
    pub async fn post_stream(&self, path: &str, body: Body) -> StatusCode {
        let mut req = Request::builder().method(Method::POST).uri(path).header("content-type", "application/json").body(body).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
        self.router.clone().oneshot(req).await.unwrap().status()
    }

    /// A request with an explicit bearer token (or none).
    pub async fn request_with(&self, method: Method, path: &str, body: Option<Value>, token: Option<&str>) -> Resp {
        self.request_with_headers(method, path, body, token, &[]).await
    }

    pub async fn request_with_headers(&self, method: Method, path: &str, body: Option<Value>, token: Option<&str>, headers: &[(&str, &str)]) -> Resp {
        let mut b = Request::builder().method(method).uri(path);
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
        }
        let mut req = match body {
            Some(v) => b.header("content-type", "application/json").body(Body::from(serde_json::to_vec(&v).unwrap())),
            None => b.body(Body::empty()),
        }
        .unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 40000))));
        let res = self.router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let body = axum::body::to_bytes(res.into_body(), 64 * 1024 * 1024).await.unwrap().to_vec();
        Resp { status, headers, body }
    }

    pub async fn get(&self, path: &str) -> Resp {
        self.request(Method::GET, path, None, As::Admin).await
    }

    pub async fn get_as(&self, path: &str, who: As) -> Resp {
        self.request(Method::GET, path, None, who).await
    }

    pub async fn post(&self, path: &str, body: Value) -> Resp {
        self.request(Method::POST, path, Some(body), As::Admin).await
    }

    pub async fn post_empty(&self, path: &str) -> Resp {
        self.request(Method::POST, path, None, As::Admin).await
    }

    pub async fn put(&self, path: &str, body: Value) -> Resp {
        self.request(Method::PUT, path, Some(body), As::Admin).await
    }

    pub async fn delete(&self, path: &str) -> Resp {
        self.request(Method::DELETE, path, None, As::Admin).await
    }

    /// Runs a statement against the test database.
    pub async fn sql(&self, sql: &str) {
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql.to_owned())).execute(&self.db).await.unwrap_or_else(|e| panic!("{e}\n{sql}"));
    }

    pub async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(r#"SELECT COUNT(*) FROM "{table}""#))).fetch_one(&self.db).await.unwrap()
    }
}

// ── Fixtures ──

/// A device that can never be polled: a loopback address of its own (hosts are unique), port 1.
pub async fn device(app: &TestApp, name: &str) -> Uuid {
    device_with_status(app, name, "Online").await
}

pub async fn device_with_status(app: &TestApp, name: &str, status: &str) -> Uuid {
    let id = Uuid::new_v4();
    let b = id.as_bytes();
    sqlx::query(
        r#"INSERT INTO "Devices" ("Id","Name","Host","Port","Username","EncryptedPassword","DeviceType","Status","CreatedAt")
           VALUES ($1,$2,$3,1,'admin','x','RouterOsRouter',$4,now())"#,
    )
    .bind(id)
    .bind(name)
    .bind(format!("127.{}.{}.{}", b[0], b[1], b[2].max(1)))
    .bind(status)
    .execute(&app.db)
    .await
    .unwrap();
    id
}

pub struct NewClient<'a> {
    pub mac: &'a str,
    pub ip: Option<&'a str>,
    pub hostname: Option<&'a str>,
    pub display_name: Option<&'a str>,
    pub connected: bool,
    pub first_seen_days_ago: i64,
}

impl<'a> NewClient<'a> {
    pub fn new(mac: &'a str) -> Self {
        NewClient { mac, ip: None, hostname: None, display_name: None, connected: true, first_seen_days_ago: 0 }
    }
}

pub async fn client(app: &TestApp, c: NewClient<'_>) -> i64 {
    sqlx::query_scalar(
        r#"INSERT INTO "Clients" ("MacAddress","IpAddress","Hostname","DisplayName","Icon","Source","IsConnected",
               "TxRate","RxRate","TxBytes","RxBytes","PrevTxBytes","PrevRxBytes","FirstSeenAt","LastSeenAt")
           VALUES ($1,$2,$3,$4,'device','Mikrotik',$5,0,0,0,0,0,0,now() - make_interval(days => $6::int),now())
           RETURNING "Id""#,
    )
    .bind(c.mac)
    .bind(c.ip)
    .bind(c.hostname)
    .bind(c.display_name)
    .bind(c.connected)
    .bind(c.first_seen_days_ago as i32)
    .fetch_one(&app.db)
    .await
    .unwrap()
}

pub struct Traffic<'a> {
    pub device: Uuid,
    pub app: &'a str,
    pub tx: i64,
    pub rx: i64,
    pub minutes_ago: i64,
    pub source_mac: Option<&'a str>,
    pub source_ip: Option<&'a str>,
    pub destination_ip: Option<&'a str>,
    pub port: Option<i32>,
    pub country: Option<&'a str>,
}

impl<'a> Traffic<'a> {
    pub fn new(device: Uuid, app: &'a str, tx: i64, rx: i64) -> Self {
        Traffic { device, app, tx, rx, minutes_ago: 5, source_mac: None, source_ip: None, destination_ip: None, port: None, country: None }
    }
}

pub async fn traffic(app: &TestApp, t: Traffic<'_>) {
    sqlx::query(
        r#"INSERT INTO "TrafficEntries" ("DeviceId","Timestamp","Application","Protocol","TxBytes","RxBytes","SourceMac",
               "SourceIp","DestinationIp","Port","DestinationCountry")
           VALUES ($1,now() - make_interval(mins => $2::int),$3,'TCP',$4,$5,$6,$7,$8,$9,$10)"#,
    )
    .bind(t.device)
    .bind(t.minutes_ago as i32)
    .bind(t.app)
    .bind(t.tx)
    .bind(t.rx)
    .bind(t.source_mac)
    .bind(t.source_ip)
    .bind(t.destination_ip)
    .bind(t.port)
    .bind(t.country)
    .execute(&app.db)
    .await
    .unwrap();
}

/// A local HTTP endpoint that answers every request with `status` and records method, path and body.
pub struct Sink {
    pub url: String,
    pub requests: Arc<parking_lot::Mutex<Vec<(String, String, Value)>>>,
}

pub async fn sink(status: u16) -> Sink {
    let requests: Arc<parking_lot::Mutex<Vec<(String, String, Value)>>> = Default::default();
    let log = requests.clone();
    let handler = move |req: Request<Body>| {
        let log = log.clone();
        async move {
            let (parts, body) = req.into_parts();
            let bytes = axum::body::to_bytes(body, 1 << 20).await.unwrap_or_default();
            let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            log.lock().push((parts.method.to_string(), parts.uri.path().to_string(), json));
            StatusCode::from_u16(status).unwrap()
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, Router::new().fallback(handler)).await.unwrap();
    });
    Sink { url, requests }
}

/// A minimal MMDB whose single record answers for every IPv4 and IPv6 address.
fn quad9_mmdb() -> Vec<u8> {
    let s = |v: &str| [&[0x40 | v.len() as u8], v.as_bytes()].concat();
    let u16 = |v: u8| vec![0xa1, v];
    let map = |pairs: &[(&str, Vec<u8>)]| {
        let mut m = vec![0xe0 | pairs.len() as u8];
        for (k, v) in pairs {
            m.extend(s(k));
            m.extend(v);
        }
        m
    };
    // One tree node; both branches point at the start of the data section (node count + 16)
    let mut db = vec![0, 0, 17, 0, 0, 17];
    db.extend([0; 16]);
    db.extend(map(&[("country_code", s("US")), ("as_name", s("Quad9")), ("as_domain", s("quad9.net"))]));
    db.extend(b"\xab\xcd\xefMaxMind.com");
    db.extend(map(&[
        ("binary_format_major_version", u16(2)),
        ("binary_format_minor_version", u16(0)),
        ("build_epoch", vec![0x01, 0x02, 1]),
        ("database_type", s("test")),
        ("description", map(&[])),
        ("ip_version", u16(6)),
        ("languages", vec![0x00, 0x04]),
        ("node_count", vec![0xc1, 1]),
        ("record_size", u16(24)),
    ]));
    db
}

/// An app whose GeoIP database places every public address in the US, at Quad9.
pub async fn app_with_geoip() -> TestApp {
    let path = std::env::temp_dir().join(format!("mn-test-{}.mmdb", uuid::Uuid::new_v4()));
    std::fs::write(&path, quad9_mmdb()).unwrap();
    let app = TestApp::with_config_and_tokens(|c| c.geoip_mmdb_path = Some(path.to_string_lossy().into_owned())).await;
    // Loaded into memory at startup
    std::fs::remove_file(&path).unwrap();
    app
}
