//! Minimal RouterOS API client (word-length protocol) over plain TCP or TLS (`api-ssl`), with
//! plaintext and challenge login.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use tokio::net::TcpStream;

use super::routeros_tls::{self, TlsSettings};

pub type Row = HashMap<String, String>;
pub type Rows = Arc<Vec<Row>>;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// Limit for reads a poll can do without (see [`RouterOsClient::execute_optional`]); several may run out in one poll.
const OPTIONAL_TIMEOUT: Duration = Duration::from_secs(20);
const REOPEN_TIMEOUT: Duration = Duration::from_secs(10);
/// How long an optional read that ran out of time is left out.
const SLOW_COMMAND_PAUSE: Duration = Duration::from_secs(600);

/// How long a read may be answered from memory.
pub mod read_age {
    use std::time::Duration;
    /// MAC table, LLDP/MNDP neighbors
    pub const DYNAMIC: Duration = Duration::from_secs(30);
    /// interfaces, addresses, routes, VLANs, bridge ports, interface lists, DHCP client
    pub const CONFIG: Duration = Duration::from_secs(300);
    /// routerboard model/serial — only re-read on a new connection
    pub const CONNECTION: Duration = Duration::from_secs(u64::MAX / 4);
}

/// A TCP or TLS stream.
trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}
type BoxIo = Box<dyn Io>;

/// Where and how to log in: kept with a connection, to open it again and to notice changed settings.
#[derive(Clone, PartialEq, Eq)]
pub struct Session {
    pub host: String,
    pub port: u16,
    pub tls: TlsSettings,
    pub user: String,
    pub password: String,
}

impl Session {
    pub fn for_device(d: &crate::models::Device, password: &str) -> Session {
        Session { host: d.host.clone(), port: d.port as u16, tls: TlsSettings::for_device(d), user: d.username.clone(), password: password.into() }
    }
}

/// Optional reads that ran out of time (keyed like [`ReadCache`]), and when.
pub type SlowReads = Arc<parking_lot::Mutex<HashMap<String, Instant>>>;

pub struct RouterOsClient {
    session: Option<Session>,
    /// Shared with the device's next connection, so a poll that fails over several slow reads doesn't start over.
    pub slow: SlowReads,
    optional_timeout: Duration,
    reader: BufReader<ReadHalf<BoxIo>>,
    writer: WriteHalf<BoxIo>,
    cache: ReadCache,
    /// Why the connection can't be used any more: a reply that wasn't read to its end (timeout, I/O error,
    /// cancelled caller) would be taken for the next command's answer.
    broken: Option<String>,
    pub last_activity: Instant,
    /// The DER certificate the router presented (TLS connections only).
    pub tls_certificate: Option<Vec<u8>>,
    /// "TLS 1.3" / "TLS 1.2" (TLS connections only).
    pub tls_version: Option<String>,
}

/// Per-connection memory of recent reads, keyed by command and query words.
#[derive(Default)]
pub struct ReadCache {
    entries: HashMap<String, (Instant, Rows)>,
}

impl ReadCache {
    pub fn key(command: &str, words: &[&str]) -> String {
        if words.is_empty() { command.to_string() } else { format!("{command}\n{}", words.join("\n")) }
    }

    /// The stored rows while they are younger than `max_age` at `now`.
    pub fn get(&self, key: &str, max_age: Duration, now: Instant) -> Option<Rows> {
        let (at, rows) = self.entries.get(key)?;
        (now.saturating_duration_since(*at) < max_age).then(|| rows.clone())
    }

    pub fn put(&mut self, key: String, rows: Rows, now: Instant) {
        self.entries.insert(key, (now, rows));
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

pub fn encode_length(len: usize) -> Vec<u8> {
    let l = len as u32;
    if len < 0x80 {
        vec![l as u8]
    } else if len < 0x4000 {
        vec![((l >> 8) | 0x80) as u8, (l & 0xFF) as u8]
    } else if len < 0x20_0000 {
        vec![((l >> 16) | 0xC0) as u8, ((l >> 8) & 0xFF) as u8, (l & 0xFF) as u8]
    } else if len < 0x1000_0000 {
        vec![((l >> 24) | 0xE0) as u8, ((l >> 16) & 0xFF) as u8, ((l >> 8) & 0xFF) as u8, (l & 0xFF) as u8]
    } else {
        vec![0xF0, ((l >> 24) & 0xFF) as u8, ((l >> 16) & 0xFF) as u8, ((l >> 8) & 0xFF) as u8, (l & 0xFF) as u8]
    }
}

pub fn encode_sentence<S: AsRef<str>>(words: &[S]) -> Vec<u8> {
    let mut out = Vec::new();
    for w in words {
        let b = w.as_ref().as_bytes();
        out.extend_from_slice(&encode_length(b.len()));
        out.extend_from_slice(b);
    }
    out.push(0);
    out
}

fn parse_attrs<'a>(words: impl Iterator<Item = &'a String>) -> Row {
    let mut r = Row::new();
    for w in words {
        if let Some(rest) = w.strip_prefix('=')
            && let Some(eq) = rest.find('=')
            && eq > 0
        {
            r.insert(rest[..eq].to_string(), rest[eq + 1..].to_string());
        }
    }
    r
}

impl RouterOsClient {
    /// Connects and logs in. Only such a connection survives a slow [`Self::execute_optional`].
    pub async fn open(session: Session, timeout: Duration) -> anyhow::Result<RouterOsClient> {
        let mut c = RouterOsClient::connect(&session.host, session.port, timeout, &session.tls).await?;
        c.login(&session.user, &session.password).await?;
        c.session = Some(session);
        Ok(c)
    }

    pub fn is_for(&self, session: &Session) -> bool {
        self.session.as_ref() == Some(session)
    }

    /// Connects over plain TCP or, unless `tls` is [`TlsSettings::Off`], TLS. A changed pinned
    /// certificate fails with [`routeros_tls::CertificateChanged`], any other handshake failure with
    /// [`routeros_tls::TlsHandshakeFailed`].
    pub async fn connect(host: &str, port: u16, timeout: Duration, tls: &TlsSettings) -> anyhow::Result<RouterOsClient> {
        let stream = tokio::time::timeout(timeout, TcpStream::connect((host, port)))
            .await
            .map_err(|_| anyhow!("Connection to {host}:{port} timed out"))??;
        stream.set_nodelay(true)?;
        {
            let sock = socket2::SockRef::from(&stream);
            let ka = socket2::TcpKeepalive::new()
                .with_time(Duration::from_secs(60))
                .with_interval(Duration::from_secs(15))
                .with_retries(4);
            let _ = sock.set_tcp_keepalive(&ka);
        }
        let (io, tls_certificate, tls_version): (BoxIo, Option<Vec<u8>>, Option<String>) = match tls {
            TlsSettings::Off => (Box::new(stream), None, None),
            settings => {
                let (config, presented) = routeros_tls::client_config(settings)?;
                let name = routeros_tls::server_name(host)?;
                let connector = tokio_rustls::TlsConnector::from(Arc::new(config));
                let handshake = tokio::time::timeout(timeout, connector.connect(name, stream))
                    .await
                    .map_err(|_| anyhow!("TLS handshake with {host}:{port} timed out"))?;
                let seen = presented.lock().clone();
                match handshake {
                    Ok(s) => {
                        let version = s.get_ref().1.protocol_version().map(|v| match v {
                            rustls::ProtocolVersion::TLSv1_3 => "TLS 1.3".to_string(),
                            rustls::ProtocolVersion::TLSv1_2 => "TLS 1.2".to_string(),
                            other => format!("{other:?}"),
                        });
                        (Box::new(s), seen, version)
                    }
                    Err(e) => return Err(routeros_tls::handshake_error(settings, seen, e)),
                }
            }
        };
        let (r, w) = tokio::io::split(io);
        Ok(RouterOsClient {
            session: None,
            slow: SlowReads::default(),
            optional_timeout: OPTIONAL_TIMEOUT,
            reader: BufReader::with_capacity(64 * 1024, r),
            writer: w,
            cache: ReadCache::default(),
            broken: None,
            last_activity: Instant::now(),
            tls_certificate,
            tls_version,
        })
    }

    pub async fn login(&mut self, user: &str, password: &str) -> anyhow::Result<()> {
        tokio::time::timeout(COMMAND_TIMEOUT, self.login_inner(user, password)).await.map_err(|_| anyhow!("Login timed out"))?
    }

    async fn login_inner(&mut self, user: &str, password: &str) -> anyhow::Result<()> {
        self.send(&["/login".to_string(), format!("=name={user}"), format!("=password={password}")]).await?;
        let mut resp = self.read_sentence().await?;
        if resp.is_empty() {
            bail!("Empty login response");
        }
        if let Some(ret) = resp.iter().find(|w| w.starts_with("=ret=")) {
            let challenge = &ret[5..];
            let hash = md5_challenge(password, challenge)?;
            self.send(&["/login".to_string(), format!("=name={user}"), format!("=response={hash}")]).await?;
            resp = self.read_sentence().await?;
        }
        if resp.iter().any(|w| w.starts_with("!trap")) {
            let msg = resp.iter().find(|w| w.starts_with("=message=")).map(|m| m[9..].to_string());
            bail!("Login failed: {}", msg.unwrap_or_else(|| "unknown error".into()));
        }
        Ok(())
    }

    /// Execute a command with `=key=value` arguments.
    pub async fn execute(&mut self, command: &str, args: &[(&str, &str)]) -> anyhow::Result<Vec<Row>> {
        let mut words = vec![command.to_string()];
        words.extend(args.iter().map(|(k, v)| format!("={k}={v}")));
        self.execute_raw(words).await
    }

    /// Execute with raw API words ("?dynamic=true", "=.proplist=a,b").
    pub async fn execute_words(&mut self, command: &str, words: &[&str]) -> anyhow::Result<Vec<Row>> {
        let mut all = vec![command.to_string()];
        all.extend(words.iter().map(|w| w.to_string()));
        self.execute_raw(all).await
    }

    /// For reads the caller can do without. One that takes too long doesn't cost the connection: it is opened
    /// again, and the command is left out for a while.
    pub async fn execute_optional(&mut self, command: &str, words: &[&str]) -> anyhow::Result<Vec<Row>> {
        let key = ReadCache::key(command, words);
        if self.slow.lock().get(&key).is_some_and(|t| t.elapsed() < SLOW_COMMAND_PAUSE) {
            bail!("'{command}' took too long and is paused for {} minutes", SLOW_COMMAND_PAUSE.as_secs() / 60);
        }
        self.slow.lock().remove(&key);
        match tokio::time::timeout(self.optional_timeout, self.execute_words(command, words)).await {
            Ok(result) => result,
            Err(_) => {
                self.slow.lock().insert(key, Instant::now());
                if let Some(mut session) = self.session.clone() {
                    // Before a certificate is pinned, hold the router to the one it just showed: the password is sent again
                    if let (TlsSettings::Pinned(None), Some(der)) = (&session.tls, &self.tls_certificate) {
                        session.tls = TlsSettings::Pinned(Some(routeros_tls::fingerprint(der)));
                    }
                    // If this fails, the device really is unreachable: the connection stays broken
                    let fresh = tokio::time::timeout(REOPEN_TIMEOUT, RouterOsClient::open(session, REOPEN_TIMEOUT))
                        .await
                        .map_err(|_| anyhow!("Reconnecting after '{command}' timed out"))??;
                    (self.reader, self.writer, self.broken) = (fresh.reader, fresh.writer, None);
                    self.last_activity = Instant::now();
                }
                bail!("'{command}' took too long")
            }
        }
    }

    /// An error once a reply was lost: every later command fails until the caller reconnects.
    pub fn ensure_usable(&self) -> anyhow::Result<()> {
        match &self.broken {
            Some(why) => Err(anyhow!("{why}")),
            None => Ok(()),
        }
    }

    async fn execute_raw(&mut self, words: Vec<String>) -> anyhow::Result<Vec<Row>> {
        self.ensure_usable()?;
        // Cleared by read_response at the end of the reply; stays set when this future is dropped before that
        self.broken = Some(format!("Command '{}' was interrupted", words[0]));
        let result = tokio::time::timeout(COMMAND_TIMEOUT, async {
            self.send(&words).await?;
            self.read_response().await
        })
        .await
        .unwrap_or_else(|_| Err(anyhow!("Command '{}' timed out", words[0])));
        if let (Err(e), Some(why)) = (&result, &mut self.broken) {
            *why = format!("{e:#}");
        }
        result
    }

    /// Answered from memory while the last identical read is younger than `max_age`.
    pub async fn execute_cached(&mut self, command: &str, max_age: Duration, words: &[&str]) -> anyhow::Result<Rows> {
        let key = ReadCache::key(command, words);
        if let Some(rows) = self.cache.get(&key, max_age, Instant::now()) {
            return Ok(rows);
        }
        // A failed read returns here and is not remembered
        let rows = Arc::new(self.execute_words(command, words).await?);
        self.cache.put(key, rows.clone(), Instant::now());
        Ok(rows)
    }

    pub fn invalidate_cache(&mut self) {
        self.cache.clear();
    }

    pub async fn execute_single(&mut self, command: &str) -> anyhow::Result<Option<Row>> {
        Ok(self.execute(command, &[]).await?.into_iter().next())
    }

    async fn read_response(&mut self) -> anyhow::Result<Vec<Row>> {
        let mut results = vec![];
        loop {
            let s = self.read_sentence().await?;
            if s.is_empty() {
                continue;
            }
            match s[0].as_str() {
                "!re" => results.push(parse_attrs(s.iter().skip(1))),
                "!done" => {
                    self.last_activity = Instant::now();
                    self.broken = None;
                    if s.len() > 1 && results.is_empty() {
                        let r = parse_attrs(s.iter().skip(1));
                        if !r.is_empty() {
                            results.push(r);
                        }
                    }
                    break;
                }
                "!trap" => {
                    let msg = s.iter().find(|w| w.starts_with("=message=")).map(|m| m[9..].to_string());
                    // Drain the !done that always follows, keeping the stream in sync
                    loop {
                        match self.read_sentence().await {
                            Ok(d) if d.first().map(String::as_str) == Some("!done") => {
                                self.broken = None;
                                break;
                            }
                            Ok(_) => continue,
                            Err(_) => break,
                        }
                    }
                    bail!("Command error: {}", msg.unwrap_or_else(|| "unknown".into()));
                }
                "!fatal" => bail!("Fatal error: {}", s[1..].join(" ")),
                _ => {}
            }
        }
        Ok(results)
    }

    /// Starts a streaming command (e.g. /log/listen); read rows with [`next_streamed`].
    pub async fn subscribe(&mut self, command: &str) -> anyhow::Result<()> {
        self.send(&[command.to_string()]).await
    }

    /// Next `!re` row of a subscription; None when the stream ended.
    pub async fn next_streamed(&mut self) -> anyhow::Result<Option<Row>> {
        loop {
            let s = self.read_sentence().await?;
            if s.is_empty() {
                continue;
            }
            match s[0].as_str() {
                "!re" => return Ok(Some(parse_attrs(s.iter().skip(1)))),
                "!done" | "!fatal" => return Ok(None),
                "!trap" => {
                    let _ = self.read_sentence().await;
                    return Ok(None);
                }
                _ => {}
            }
        }
    }

    async fn send(&mut self, words: &[String]) -> anyhow::Result<()> {
        self.writer.write_all(&encode_sentence(words)).await.context("write to router")?;
        // TLS buffers records until flushed; a no-op on plain TCP
        self.writer.flush().await.context("write to router")?;
        Ok(())
    }

    async fn read_sentence(&mut self) -> anyhow::Result<Vec<String>> {
        let mut s = vec![];
        loop {
            let w = self.read_word().await?;
            if w.is_empty() {
                break;
            }
            s.push(w);
        }
        Ok(s)
    }

    async fn read_word(&mut self) -> anyhow::Result<String> {
        let len = self.read_length().await?;
        if len == 0 {
            return Ok(String::new());
        }
        let mut buf = vec![0u8; len as usize];
        self.reader.read_exact(&mut buf).await.map_err(|_| anyhow!("Connection closed"))?;
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    async fn byte(&mut self) -> anyhow::Result<u64> {
        Ok(self.reader.read_u8().await.map_err(|_| anyhow!("Connection closed"))? as u64)
    }

    async fn read_length(&mut self) -> anyhow::Result<u64> {
        let first = self.byte().await?;
        if first & 0x80 == 0 {
            return Ok(first);
        }
        if first & 0xC0 == 0x80 {
            return Ok(((first & 0x3F) << 8) | self.byte().await?);
        }
        if first & 0xE0 == 0xC0 {
            let b2 = self.byte().await?;
            let b3 = self.byte().await?;
            return Ok(((first & 0x1F) << 16) | (b2 << 8) | b3);
        }
        if first & 0xF0 == 0xE0 {
            let b2 = self.byte().await?;
            let b3 = self.byte().await?;
            let b4 = self.byte().await?;
            return Ok(((first & 0x0F) << 24) | (b2 << 16) | (b3 << 8) | b4);
        }
        let b2 = self.byte().await?;
        let b3 = self.byte().await?;
        let b4 = self.byte().await?;
        let b5 = self.byte().await?;
        Ok((b2 << 24) | (b3 << 16) | (b4 << 8) | b5)
    }
}

fn md5_challenge(password: &str, challenge: &str) -> anyhow::Result<String> {
    use md5::{Digest, Md5};
    let ch = hex::decode(challenge)?;
    let mut h = Md5::new();
    h.update([0u8]);
    h.update(password.as_bytes());
    h.update(&ch);
    Ok(format!("00{}", hex::encode(h.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lengths() {
        assert_eq!(encode_length(5), vec![5]);
        assert_eq!(encode_length(0x80), vec![0x80, 0x80]);
        assert_eq!(encode_length(0x4000), vec![0xC0, 0x40, 0x00]);
        assert_eq!(encode_sentence(&["/login"]), [&[6u8][..], b"/login", &[0]].concat());
    }

    #[test]
    fn encode_length_by_size_class() {
        let cases: [(usize, &[u8]); 11] = [
            (0, &[0x00]),
            (1, &[0x01]),
            (0x7F, &[0x7F]),
            (0x80, &[0x80, 0x80]),
            (0xFF, &[0x80, 0xFF]),
            (0x3FFF, &[0xBF, 0xFF]),
            (0x4000, &[0xC0, 0x40, 0x00]),
            (0x1F_FFFF, &[0xDF, 0xFF, 0xFF]),
            (0x20_0000, &[0xE0, 0x20, 0x00, 0x00]),
            (0x0FFF_FFFF, &[0xEF, 0xFF, 0xFF, 0xFF]),
            (0x1000_0000, &[0xF0, 0x10, 0x00, 0x00, 0x00]),
        ];
        for (len, expected) in cases {
            assert_eq!(encode_length(len), expected, "{len:#x}");
        }
    }

    #[test]
    fn md5_challenge_produces_prefixed_hex() {
        let hash = md5_challenge("password", "0123456789abcdef").unwrap(); // gitleaks:allow (test value)
        assert_eq!(hash.len(), 34);
        assert!(hash.starts_with("00"));
        assert!(hash[2..].chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{hash}");
        // RouterOS: md5(0x00 + password + challenge bytes)
        assert_eq!(hash, "00ac05521193a4f444ab2cf628616b35c6");
    }

    #[test]
    fn md5_challenge_depends_on_password_and_challenge() {
        let base = md5_challenge("password", "0123456789abcdef").unwrap(); // gitleaks:allow (test value)
        assert_ne!(base, md5_challenge("pass2", "0123456789abcdef").unwrap()); // gitleaks:allow (test value)
        assert_ne!(base, md5_challenge("password", "fedcba9876543210").unwrap()); // gitleaks:allow (test value)
        assert_eq!(md5_challenge("", "0123456789abcdef").unwrap().len(), 34);
    }

    #[test]
    fn encode_sentence_length_prefixed_words_and_terminator() {
        let bytes = encode_sentence(&["/ip/address/print", "?dynamic=true"]);
        let expected = [&[17u8][..], b"/ip/address/print", &[13], b"?dynamic=true", &[0]].concat();
        assert_eq!(bytes, expected);
    }

    /// Minimal fake router: answers every sentence with two !re rows and !done in a single write
    /// (the first `traps` sentences get `!trap` + `!done` instead).
    async fn fake_router_with(mut traps: usize) -> (u16, std::sync::Arc<parking_lot::Mutex<Vec<Vec<String>>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let received = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
        let log = received.clone();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            loop {
                let mut sentence = Vec::new();
                loop {
                    let mut len = [0u8; 1];
                    if socket.read_exact(&mut len).await.is_err() || len[0] == 0 {
                        break;
                    }
                    let mut buf = vec![0u8; len[0] as usize];
                    socket.read_exact(&mut buf).await.unwrap();
                    sentence.push(String::from_utf8(buf).unwrap());
                }
                if sentence.is_empty() {
                    return;
                }
                log.lock().push(sentence);
                if traps > 0 {
                    traps -= 1;
                    let reply = [encode_sentence(&["!trap", "=message=router went away"]), encode_sentence(&["!done"])].concat();
                    socket.write_all(&reply).await.unwrap();
                    continue;
                }
                let reply = [
                    encode_sentence(&["!re", "=address=10.0.0.1/24", "=interface=bridge"]),
                    encode_sentence(&["!re", "=address=192.168.1.1/24", "=interface=ether2"]),
                    encode_sentence(&["!done"]),
                ]
                .concat();
                socket.write_all(&reply).await.unwrap();
            }
        });
        (port, received)
    }

    async fn fake_router() -> (u16, std::sync::Arc<parking_lot::Mutex<Vec<Vec<String>>>>) {
        fake_router_with(0).await
    }

    #[tokio::test]
    async fn execute_cached_parses_rows_and_asks_once_within_max_age() {
        let (port, received) = fake_router().await;
        let mut client = RouterOsClient::connect("127.0.0.1", port, Duration::from_secs(5), &TlsSettings::Off).await.unwrap();

        let first = client.execute_cached("/ip/address/print", read_age::CONFIG, &[]).await.unwrap();
        let second = client.execute_cached("/ip/address/print", read_age::CONFIG, &[]).await.unwrap();
        let route = client
            .execute_cached("/ip/route/print", read_age::CONFIG, &["?dst-address=0.0.0.0/0"])
            .await
            .unwrap();
        client.invalidate_cache();
        let after_invalidate = client.execute_cached("/ip/address/print", read_age::CONFIG, &[]).await.unwrap();

        assert!(Arc::ptr_eq(&first, &second));
        assert!(!Arc::ptr_eq(&first, &after_invalidate));
        let addresses: Vec<&str> = first.iter().map(|r| r["address"].as_str()).collect();
        assert_eq!(addresses, ["10.0.0.1/24", "192.168.1.1/24"]);
        assert_eq!(route.len(), 2);
        assert_eq!(
            *received.lock(),
            vec![
                vec!["/ip/address/print".to_string()],
                vec!["/ip/route/print".to_string(), "?dst-address=0.0.0.0/0".to_string()],
                vec!["/ip/address/print".to_string()],
            ]
        );
    }

    fn rows(n: usize) -> Rows {
        Arc::new(vec![Row::from([("n".to_string(), n.to_string())])])
    }

    #[test]
    fn read_cache_answers_from_memory_until_max_age_has_passed() {
        let start = Instant::now();
        let mut cache = ReadCache::default();
        let key = ReadCache::key("/ip/address/print", &[]);
        cache.put(key.clone(), rows(1), start);
        assert!(cache.get(&key, read_age::DYNAMIC, start + read_age::DYNAMIC - Duration::from_secs(1)).is_some());
        assert!(cache.get(&key, read_age::DYNAMIC, start + read_age::DYNAMIC).is_none());
    }

    #[test]
    fn read_cache_keeps_different_commands_and_queries_apart() {
        let now = Instant::now();
        let mut cache = ReadCache::default();
        cache.put(ReadCache::key("/interface/print", &[]), rows(1), now);
        assert!(cache.get(&ReadCache::key("/interface/vlan/print", &[]), read_age::CONFIG, now).is_none());
        assert!(cache.get(&ReadCache::key("/interface/print", &["?type=vlan"]), read_age::CONFIG, now).is_none());
        assert_eq!(cache.get(&ReadCache::key("/interface/print", &[]), read_age::CONFIG, now).unwrap()[0]["n"], "1");
    }

    #[test]
    fn read_cache_connection_age_never_expires() {
        let start = Instant::now();
        let mut cache = ReadCache::default();
        cache.put("/system/routerboard/print".into(), rows(1), start);
        let month_later = start + Duration::from_secs(30 * 86400);
        assert!(cache.get("/system/routerboard/print", read_age::CONNECTION, month_later).is_some());
    }

    #[test]
    fn read_cache_clear_forces_a_fresh_read() {
        let now = Instant::now();
        let mut cache = ReadCache::default();
        cache.put("/interface/print".into(), rows(1), now);
        cache.clear();
        assert!(cache.get("/interface/print", read_age::CONFIG, now).is_none());
    }

    #[tokio::test]
    async fn a_command_after_a_lost_reply_fails_instead_of_reading_it() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (answer, wait) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            wait.await.unwrap();
            // The reply to the first command, sent after its caller gave up
            socket.write_all(&[encode_sentence(&["!re", "=address=fe80::1"]), encode_sentence(&["!done"])].concat()).await.unwrap();
            std::future::pending::<()>().await;
        });
        let mut client = RouterOsClient::connect("127.0.0.1", port, Duration::from_secs(5), &TlsSettings::Off).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(50), client.execute("/ipv6/neighbor/print", &[])).await.is_err());
        answer.send(()).unwrap();

        let err = client.execute("/ip/dhcp-server/lease/print", &[]).await.unwrap_err();
        assert!(err.to_string().contains("/ipv6/neighbor/print"), "{err}");
        assert!(client.ensure_usable().is_err());
    }

    #[tokio::test]
    async fn a_slow_optional_read_is_paused_and_keeps_the_connection() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut open = vec![];
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                open.push(tokio::spawn(async move {
                    let mut sentence: Vec<String> = vec![];
                    while let Ok(len) = socket.read_u8().await {
                        if len > 0 {
                            let mut word = vec![0u8; len as usize];
                            socket.read_exact(&mut word).await.unwrap();
                            sentence.push(String::from_utf8(word).unwrap());
                            continue;
                        }
                        // Never answers the DNS dump
                        if !sentence[0].starts_with("/ip/dns") {
                            socket.write_all(&encode_sentence(&["!done"])).await.unwrap();
                        }
                        sentence.clear();
                    }
                }));
            }
        });
        let session = Session { host: "127.0.0.1".into(), port, tls: TlsSettings::Off, user: "u".into(), password: "p".into() };
        let mut client = RouterOsClient::open(session, Duration::from_secs(5)).await.unwrap();
        client.optional_timeout = Duration::from_millis(100);

        assert!(client.execute_optional("/ip/dns/cache/print", &[]).await.unwrap_err().to_string().contains("took too long"));
        client.ensure_usable().unwrap();
        client.execute("/ip/arp/print", &[]).await.unwrap();
        assert!(client.execute_optional("/ip/dns/cache/print", &[]).await.unwrap_err().to_string().contains("paused"));
        client.execute_optional("/ppp/active/print", &[]).await.unwrap();
        // The same menu read another way isn't paused
        let other = client.execute_optional("/ip/dns/cache/print", &["=.proplist=name"]).await.unwrap_err();
        assert!(!other.to_string().contains("paused"), "{other}");

        // Without a session to open again (never logged in here) the loss is reported
        let mut plain = RouterOsClient::connect("127.0.0.1", port, Duration::from_secs(5), &TlsSettings::Off).await.unwrap();
        plain.optional_timeout = Duration::from_millis(100);
        plain.execute_optional("/ip/dns/cache/print", &[]).await.unwrap_err();
        assert!(plain.ensure_usable().is_err());
    }

    #[tokio::test]
    async fn reopening_holds_an_unpinned_router_to_the_certificate_it_showed() {
        use routeros_tls::tests::{ca_and_leaf, tls_listener};
        let ((_, cert, key), (_, other_cert, other_key)) = (ca_and_leaf(), ca_and_leaf());
        let (listener, router) = tls_listener(cert, key).await;
        let (_, attacker) = tls_listener(other_cert, other_key).await;
        let port = listener.local_addr().unwrap().port();
        let attacker_got_in = tokio::spawn(async move {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut s = router.accept(tcp).await.unwrap();
            // Answers the login, then nothing
            while s.read_u8().await.unwrap() != 0 {}
            s.write_all(&encode_sentence(&["!done"])).await.unwrap();
            let (tcp, _) = listener.accept().await.unwrap();
            let Ok(mut other) = attacker.accept(tcp).await else { return false };
            other.read_u8().await.is_ok()
        });
        let session = Session { host: "127.0.0.1".into(), port, tls: TlsSettings::Pinned(None), user: "u".into(), password: "p".into() };
        let mut client = RouterOsClient::open(session.clone(), Duration::from_secs(5)).await.unwrap();
        client.optional_timeout = Duration::from_millis(100);

        let err = client.execute_optional("/ip/dns/cache/print", &[]).await.unwrap_err();
        assert!(err.downcast_ref::<routeros_tls::CertificateChanged>().is_some(), "{err:#}");
        assert!(!attacker_got_in.await.unwrap());
        assert!(client.ensure_usable().is_err() && client.is_for(&session));
    }

    #[tokio::test]
    async fn execute_cached_does_not_remember_a_failed_read() {
        let (port, received) = fake_router_with(1).await;
        let mut client = RouterOsClient::connect("127.0.0.1", port, Duration::from_secs(5), &TlsSettings::Off).await.unwrap();

        let err = client.execute_cached("/ip/route/print", read_age::DYNAMIC, &[]).await.unwrap_err();
        assert!(err.to_string().contains("router went away"), "{err}");
        // A refused command was answered in full: the connection stays usable
        client.ensure_usable().unwrap();
        let rows = client.execute_cached("/ip/route/print", read_age::DYNAMIC, &[]).await.unwrap();

        assert_eq!(rows.len(), 2);
        assert_eq!(received.lock().len(), 2);
    }
}
