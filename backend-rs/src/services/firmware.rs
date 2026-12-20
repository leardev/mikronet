//! Checks the MikroTik RSS feed for new RouterOS releases every 6 hours.

use std::sync::LazyLock;
use std::time::Duration;

use chrono::{DateTime, Utc};
use regex::Regex;

use crate::services::routeros_version;
use crate::state::AppCtx;

const FEED: &str = "https://cdn.mikrotik.com/routeros/latest-stable-and-long-term.rss";
pub const TRACKED: &[&str] = &["stable", "long-term"];

static TITLE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^RouterOS\s+(\S+)\s+\[([^\]]+)\]$").unwrap());
static ITEM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<item>(.*?)</item>").unwrap());

pub fn parse_title(title: &str) -> Option<(String, Vec<String>)> {
    let c = TITLE_RE.captures(title.trim())?;
    let channels = c[2].split(',').map(str::trim).filter(|x| TRACKED.contains(x)).map(str::to_string).collect();
    Some((c[1].to_string(), channels))
}

fn tag(item: &str, name: &str) -> Option<String> {
    let re = Regex::new(&format!(r"(?s)<{name}>(.*?)</{name}>")).ok()?;
    let v = re.captures(item)?[1].trim().to_string();
    let v = v.strip_prefix("<![CDATA[").and_then(|s| s.strip_suffix("]]>")).map(str::to_string).unwrap_or(v);
    Some(v.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">"))
}

pub async fn run(ctx: AppCtx) {
    tokio::time::sleep(Duration::from_secs(120)).await;
    loop {
        if let Err(e) = check(&ctx).await {
            tracing::warn!("Firmware check failed: {e:#}");
        }
        tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
    }
}

async fn check(ctx: &AppCtx) -> anyhow::Result<()> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(15)).user_agent(super::net::USER_AGENT.as_str()).build()?;
    let xml = match client.get(FEED).send().await.and_then(|r| r.error_for_status()) {
        Ok(r) => r.text().await?,
        Err(e) => {
            tracing::debug!("Failed to fetch firmware RSS feed: {e}");
            return Ok(());
        }
    };
    for m in ITEM_RE.captures_iter(&xml) {
        let item = &m[1];
        let Some(title) = tag(item, "title").filter(|t| !t.is_empty()) else { continue };
        let Some((version, channels)) = parse_title(&title) else { continue };
        if channels.is_empty() {
            continue;
        }
        let link = tag(item, "link");
        let release: Option<DateTime<Utc>> =
            tag(item, "pubDate").and_then(|p| DateTime::parse_from_rfc2822(&p).ok()).map(|d| d.with_timezone(&Utc));
        for ch in channels {
            let inserted = sqlx::query(
                r#"INSERT INTO "FirmwareReleases" ("Channel","Version","ReleaseDate","ChangelogUrl","CheckedAt") VALUES ($1,$2,$3,$4,$5)
                   ON CONFLICT ("Channel","Version") DO NOTHING"#,
            )
            .bind(&ch)
            .bind(&version)
            .bind(release)
            .bind(&link)
            .bind(Utc::now())
            .execute(&ctx.db)
            .await?
            .rows_affected();
            if inserted > 0 {
                tracing::info!("New RouterOS {ch} firmware: {version}");
            }
        }
    }
    let stale = sqlx::query(r#"DELETE FROM "FirmwareReleases" WHERE NOT ("Channel" = ANY($1))"#)
        .bind(TRACKED.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        .execute(&ctx.db)
        .await?
        .rows_affected();
    if stale > 0 {
        tracing::info!("Removed {stale} firmware rows with unrecognised channels");
    }
    let releases: Vec<(String, String)> = sqlx::query_as(r#"SELECT "Channel","Version" FROM "FirmwareReleases""#).fetch_all(&ctx.db).await?;
    let stable = routeros_version::latest(releases.iter().filter(|r| r.0 == "stable").map(|r| r.1.as_str())).map(str::to_string);
    let lts = routeros_version::latest(releases.iter().filter(|r| r.0 == "long-term").map(|r| r.1.as_str())).map(str::to_string);
    if stable.is_none() && lts.is_none() {
        return Ok(());
    }
    let devices: Vec<(String, String)> = sqlx::query_as(
        r#"SELECT "Name","FirmwareVersion" FROM "Devices" WHERE "FirmwareVersion" IS NOT NULL AND "DeviceType" IN ('RouterOsRouter','RouterOsSwitch')"#,
    )
    .fetch_all(&ctx.db)
    .await?;
    let outdated: Vec<&str> = devices
        .iter()
        .filter(|(_, v)| routeros_version::is_outdated(v.split(' ').next().unwrap_or(""), stable.as_deref(), lts.as_deref()))
        .map(|(n, _)| n.as_str())
        .collect();
    if !outdated.is_empty() {
        let (version, channel) = match &stable {
            Some(s) => (s.clone(), "stable"),
            None => (lts.clone().unwrap(), "long-term"),
        };
        ctx.alerts.enqueue_simple(
            "FirmwareAvailable",
            format!("RouterOS {version} ({channel}) available. Devices on older firmware: {}", outdated.join(", ")),
            None,
        );
        ctx.hub.firmware_available(&version, channel);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_title_single_channel() {
        assert_eq!(parse_title("RouterOS 7.21.5 [long-term]"), Some(("7.21.5".into(), vec!["long-term".into()])));
    }

    #[test]
    fn parse_title_multiple_channels_keeps_only_tracked_ones() {
        // The feed started publishing one release across several channels at once
        assert_eq!(
            parse_title("RouterOS 7.24.1 [stable, testing, development]"),
            Some(("7.24.1".into(), vec!["stable".into()]))
        );
    }

    #[test]
    fn parse_title_untracked_channels_only_returns_no_channels() {
        let (_, channels) = parse_title("RouterOS 7.25beta3 [testing, development]").unwrap();
        assert!(channels.is_empty());
    }

    #[test]
    fn parse_title_unparseable_is_none() {
        for title in ["MikroTik RouterOS Stable and Long-Term releases", "RouterOS 7.24.1", ""] {
            assert_eq!(parse_title(title), None, "{title:?}");
        }
    }

    #[test]
    fn latest_picks_highest_version_regardless_of_order() {
        use crate::services::routeros_version::latest;
        assert_eq!(latest(["7.23.3", "7.24.1", "7.9.2"]), Some("7.24.1"));
        assert_eq!(latest([]), None);
    }
}
