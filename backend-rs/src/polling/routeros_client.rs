//! Minimal RouterOS API client (word-length protocol), plaintext and challenge login.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};

pub type Row = HashMap<String, String>;
pub type Rows = Arc<Vec<Row>>;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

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

pub struct RouterOsClient {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    cache: HashMap<String, (Instant, Rows)>,
    pub last_activity: Instant,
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
        if let Some(rest) = w.strip_prefix('=') {
            if let Some(eq) = rest.find('=') {
                if eq > 0 {
                    r.insert(rest[..eq].to_string(), rest[eq + 1..].to_string());
                }
            }
        }
    }
    r
}

impl RouterOsClient {
    pub async fn connect(host: &str, port: u16, timeout: Duration) -> anyhow::Result<RouterOsClient> {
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
        let (r, w) = stream.into_split();
        Ok(RouterOsClient {
            reader: BufReader::with_capacity(64 * 1024, r),
            writer: w,
            cache: HashMap::new(),
            last_activity: Instant::now(),
        })
    }

    pub async fn login(&mut self, user: &str, password: &str) -> anyhow::Result<()> {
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

    async fn execute_raw(&mut self, words: Vec<String>) -> anyhow::Result<Vec<Row>> {
        tokio::time::timeout(COMMAND_TIMEOUT, async {
            self.send(&words).await?;
            self.read_response().await
        })
        .await
        .map_err(|_| anyhow!("Command '{}' timed out", words[0]))?
    }

    /// Answered from memory while the last identical read is younger than `max_age`.
    pub async fn execute_cached(&mut self, command: &str, max_age: Duration, words: &[&str]) -> anyhow::Result<Rows> {
        let key = if words.is_empty() { command.to_string() } else { format!("{command}\n{}", words.join("\n")) };
        if let Some((at, rows)) = self.cache.get(&key) {
            if at.elapsed() < max_age {
                return Ok(rows.clone());
            }
        }
        let rows = Arc::new(self.execute_words(command, words).await?);
        self.cache.insert(key, (Instant::now(), rows.clone()));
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
                            Ok(d) if d.first().map(String::as_str) == Some("!done") => break,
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
}
