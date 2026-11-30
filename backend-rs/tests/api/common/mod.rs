//! Test harness: a freshly migrated TimescaleDB database per test and the real router on top of it.
//!
//! `TEST_DATABASE_URL` points at a Postgres server with the TimescaleDB extension, as an ADO-style
//! connection string without a database, e.g. `Host=localhost;Port=5432;Username=postgres;Password=postgres`
//! (`backend-rs/build.sh test` starts one). The schema is migrated once into a template database; every
//! test gets its own copy, which is dropped again when the test ends.

#![allow(dead_code)]

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use mikrotik_network::config::Config;
use mikrotik_network::state::AppCtx;
use serde_json::Value;
use sqlx::{Connection, PgConnection, PgPool};
use tokio::sync::OnceCell;
use tower::ServiceExt;
use uuid::Uuid;

const TEMPLATE: &str = "mn_test_template";
const TEST_JWT_KEY: &str = "integration-test-signing-key-mikrotik-network";

static TEMPLATE_READY: OnceCell<()> = OnceCell::const_new();

fn server() -> String {
    std::env::var("TEST_DATABASE_URL").expect(
        "TEST_DATABASE_URL is not set: these tests need a TimescaleDB server (backend-rs/build.sh test starts one)",
    )
}

fn conn_str(database: &str) -> String {
    format!("{};Database={database}", server().trim_end_matches(';'))
}

async fn admin() -> PgConnection {
    let opts = mikrotik_network::db::connect_options(&conn_str("postgres")).unwrap();
    // The server may still be starting (CI service containers)
    let mut attempt = 0;
    loop {
        match PgConnection::connect_with(&opts).await {
            Ok(c) => return c,
            Err(e) if attempt < 60 => {
                attempt += 1;
                if attempt == 1 {
                    eprintln!("waiting for the test database server: {e}");
                }
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            Err(e) => panic!("connect to the test database server: {e}"),
        }
    }
}

async fn exec(conn: &mut PgConnection, sql: &str) -> Result<(), sqlx::Error> {
    sqlx::raw_sql(sql).execute(conn).await.map(|_| ())
}

/// Migrates the template database once per test run.
async fn ensure_template() {
    TEMPLATE_READY
        .get_or_init(|| async {
            let mut c = admin().await;
            exec(&mut c, &format!(r#"DROP DATABASE IF EXISTS "{TEMPLATE}" WITH (FORCE)"#)).await.unwrap();
            exec(&mut c, &format!(r#"CREATE DATABASE "{TEMPLATE}""#)).await.unwrap();
            mikrotik_network::db::migrate(&conn_str(TEMPLATE)).await.expect("migrate the template database");
            // TimescaleDB's scheduler keeps a connection to every database with the extension, which
            // blocks copying it; a template that refuses connections gets none
            exec(&mut c, &format!(r#"ALTER DATABASE "{TEMPLATE}" WITH ALLOW_CONNECTIONS false IS_TEMPLATE true"#))
                .await
                .unwrap();
            exec(
                &mut c,
                &format!("SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '{TEMPLATE}' AND pid <> pg_backend_pid()"),
            )
            .await
            .unwrap();
            let _ = c.close().await;
        })
        .await;
}

/// A migrated database of its own, dropped when this value goes out of scope.
pub struct TestDb {
    pub name: String,
    pub pool: PgPool,
}

impl TestDb {
    pub async fn new() -> TestDb {
        ensure_template().await;
        let name = format!("mn_test_{}", Uuid::new_v4().simple());
        let mut c = admin().await;
        let mut attempt = 0;
        loop {
            match exec(&mut c, &format!(r#"CREATE DATABASE "{name}" TEMPLATE "{TEMPLATE}""#)).await {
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
        TestDb { name, pool }
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        let name = std::mem::take(&mut self.name);
        // Async cleanup from a destructor: a short-lived runtime on its own thread
        let _ = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            rt.block_on(async {
                let mut c = admin().await;
                let _ = exec(&mut c, &format!(r#"DROP DATABASE IF EXISTS "{name}" WITH (FORCE)"#)).await;
                let _ = c.close().await;
            });
        })
        .join();
    }
}

pub fn test_config(db_name: &str) -> Config {
    Config {
        connection_string: conn_str(db_name),
        listen: "127.0.0.1:0".into(),
        geoip_mmdb_path: Some("/nonexistent/ipinfo_lite.mmdb".into()),
        geoip_token: None,
        dpapi_keys_path: std::env::temp_dir().join(format!("mn-test-keys-{db_name}")).to_string_lossy().into_owned(),
        ids_rules_file: None,
        test_jwt_key: Some(TEST_JWT_KEY.into()),
        cors_origins: vec!["http://localhost:5173".into()],
        seed_demo_data: false,
        dns_syslog_port: 0,
        disable_background: true,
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
    admin_token: String,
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
        let test_db = TestDb::new().await;
        let config = test_config(&test_db.name);
        let icons = mikrotik_network::services::geoip::IconService::from_json(
            mikrotik_network::services::classifier::EMBEDDED_SIGNATURES,
        );
        let ctx = mikrotik_network::server::build_state(config, test_db.pool.clone(), icons).await.expect("build state");
        let router = mikrotik_network::server::build_router(ctx.clone());
        let mut app = TestApp {
            db: test_db.pool.clone(),
            ctx,
            router,
            admin_token: String::new(),
            viewer_token: String::new(),
            _test_db: test_db,
        };
        app.admin_token = app.token("test-admin", "admin").await;
        app.viewer_token = app.token("test-viewer", "viewer").await;
        app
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

    /// A request with an explicit bearer token (or none).
    pub async fn request_with(&self, method: Method, path: &str, body: Option<Value>, token: Option<&str>) -> Resp {
        let mut b = Request::builder().method(method).uri(path);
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

    pub async fn patch(&self, path: &str, body: Value) -> Resp {
        self.request(Method::PATCH, path, Some(body), As::Admin).await
    }

    pub async fn delete(&self, path: &str) -> Resp {
        self.request(Method::DELETE, path, None, As::Admin).await
    }

    /// Runs a statement against the test database.
    pub async fn sql(&self, sql: &str) {
        sqlx::raw_sql(sql).execute(&self.db).await.unwrap_or_else(|e| panic!("{e}\n{sql}"));
    }

    pub async fn count(&self, table: &str) -> i64 {
        sqlx::query_scalar(&format!(r#"SELECT COUNT(*) FROM "{table}""#)).fetch_one(&self.db).await.unwrap()
    }
}

pub type Ctx = Arc<mikrotik_network::state::AppState>;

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
