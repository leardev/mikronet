//! Checks GitHub for a newer MikroNet release every 6 hours, unless an admin turned that off.
//!
//! A release build compares version numbers. Any other build knows the commit it was made from (see
//! `scripts/compose.sh`), and GitHub's compare API tells whether that commit contains the release, so
//! neither the build nor the server needs a git repository.

use std::cmp::Ordering;
use std::time::Duration;

use anyhow::{Context, bail};
use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::services::routeros_version::compare;
use crate::services::settings;
use crate::state::AppCtx;
use crate::version::BuildInfo;

pub const GITHUB_API: &str = "https://api.github.com";
const REPO: &str = "leardev/mikronet";
pub const ENABLED_KEY: &str = "updates.enabled";
const RESULT_KEY: &str = "updates.latest";

const INTERVAL: Duration = Duration::from_secs(6 * 3600);
const RETRY: Duration = Duration::from_secs(30 * 60);
const TIMEOUT: Duration = Duration::from_secs(20);
/// Only stops a broken server: both answers are far smaller.
const MAX_BODY: usize = 4 << 20;
/// GitHub allows 60 requests an hour without a token: repeated "Check now" clicks reuse the last answer.
const REUSE_SECS: i64 = 60;

#[derive(Default)]
pub struct UpdateChecks {
    running: tokio::sync::Mutex<()>,
    /// Why the last check failed; `None` after a successful one.
    error: parking_lot::Mutex<Option<String>>,
}

/// What GitHub answered last, as stored in the settings.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Latest {
    version: String,
    released_at: Option<DateTime<Utc>>,
    checked_at: DateTime<Utc>,
    /// The commit `included` is about: a rebuilt server has to ask again.
    commit: Option<String>,
    /// Whether that commit contains the release; `None` if GitHub wasn't asked or doesn't know the commit.
    included: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Update checks are turned off.
    Off,
    /// Not checked yet.
    Pending,
    Current,
    Available,
    /// This build doesn't know its commit, or GitHub doesn't.
    Unknown,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub enabled: bool,
    pub status: Status,
    /// `None` for a build that isn't a release.
    pub current_version: Option<String>,
    pub commit: Option<String>,
    pub latest_version: Option<String>,
    pub released_at: Option<DateTime<Utc>>,
    pub release_url: Option<String>,
    pub checked_at: Option<DateTime<Utc>>,
    pub error: Option<String>,
}

/// On unless an admin turned the checks off.
pub async fn enabled(ctx: &AppCtx) -> anyhow::Result<bool> {
    settings::get_bool(&ctx.db, ENABLED_KEY, true).await
}

fn at_least(version: Option<&str>, latest: &str) -> bool {
    version.is_some_and(|v| compare(v, latest) != Ordering::Less)
}

fn evaluate(build: &BuildInfo, latest: &Latest) -> Status {
    if at_least(build.version.as_deref(), &latest.version) || at_least(build.base_version.as_deref(), &latest.version) {
        return Status::Current;
    }
    if build.version.is_some() {
        return Status::Available;
    }
    if latest.commit != build.commit {
        return Status::Pending;
    }
    match latest.included {
        Some(true) => Status::Current,
        Some(false) => Status::Available,
        // A commit that was never pushed: go by the release it was built on
        None if build.base_version.is_some() => Status::Available,
        None => Status::Unknown,
    }
}

/// "v1.2.0" → "1.2.0". The tag goes into URLs and messages, so anything unusual is refused.
fn version_of(tag: &str) -> Option<&str> {
    let v = tag.strip_prefix('v').unwrap_or(tag);
    let plain = v.len() <= 40 && v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c));
    (plain && crate::services::routeros_version::parse(v).is_some()).then_some(v)
}

fn release_url(version: &str) -> String {
    format!("https://github.com/{REPO}/releases/tag/v{version}")
}

async fn stored(ctx: &AppCtx) -> anyhow::Result<Option<Latest>> {
    Ok(settings::get(&ctx.db, RESULT_KEY).await?.and_then(|v| serde_json::from_str(&v).ok()))
}

pub async fn status(ctx: &AppCtx) -> anyhow::Result<UpdateStatus> {
    let enabled = enabled(ctx).await?;
    let latest = if enabled { stored(ctx).await? } else { None };
    let build = &ctx.config.build;
    Ok(UpdateStatus {
        enabled,
        status: match &latest {
            _ if !enabled => Status::Off,
            Some(l) => evaluate(build, l),
            None => Status::Pending,
        },
        current_version: build.version.clone(),
        commit: build.commit.clone(),
        release_url: latest.as_ref().map(|l| release_url(&l.version)),
        released_at: latest.as_ref().and_then(|l| l.released_at),
        checked_at: latest.as_ref().map(|l| l.checked_at),
        latest_version: latest.map(|l| l.version),
        error: ctx.ext.updates.error.lock().clone().filter(|_| enabled),
    })
}

pub async fn set_enabled(ctx: &AppCtx, enabled: bool) -> anyhow::Result<()> {
    settings::upsert_bool(&ctx.db, ENABLED_KEY, enabled).await?;
    if !enabled {
        settings::delete(&ctx.db, RESULT_KEY).await?;
        *ctx.ext.updates.error.lock() = None;
    }
    Ok(())
}

/// `None` when GitHub answers 404.
async fn get<T: DeserializeOwned>(ctx: &AppCtx, path: &str) -> anyhow::Result<Option<T>> {
    let mut res = ctx
        .http
        .get(format!("{}/repos/{REPO}/{path}", ctx.config.github_api))
        .header("accept", "application/vnd.github+json")
        .timeout(TIMEOUT)
        .send()
        .await
        .context("Couldn't reach GitHub. Check the server's internet connection.")?;
    match res.status() {
        StatusCode::OK => {}
        StatusCode::NOT_FOUND => return Ok(None),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            bail!("GitHub is limiting requests from this server's address. Try again in an hour.")
        }
        s => bail!("GitHub answered with an error (HTTP {}). Try again later.", s.as_u16()),
    }
    let mut body = vec![];
    while let Some(chunk) = res.chunk().await.context("The connection to GitHub was interrupted. Try again.")? {
        if body.len() + chunk.len() > MAX_BODY {
            bail!("GitHub sent an unexpected answer. Try again later.");
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map(Some).context("GitHub sent an unexpected answer. Try again later.")
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    published_at: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct Comparison {
    status: String,
}

/// Whether `commit` contains the release `tag`; `None` if GitHub doesn't know the commit.
async fn includes(ctx: &AppCtx, tag: &str, commit: &str) -> anyhow::Result<Option<bool>> {
    // The second page has the same status without the list of changed files, which can be megabytes
    let cmp: Option<Comparison> = get(ctx, &format!("compare/{}...{commit}?per_page=1&page=2", urlencoding::encode(tag))).await?;
    Ok(match cmp.as_ref().map(|c| c.status.as_str()) {
        Some("ahead" | "identical") => Some(true),
        Some("behind" | "diverged") => Some(false),
        _ => None,
    })
}

async fn fetch(ctx: &AppCtx) -> anyhow::Result<Latest> {
    // Leaves out drafts and pre-releases
    let release: Release = get(ctx, "releases/latest").await?.context("GitHub has no MikroNet release to compare with.")?;
    let version = version_of(&release.tag_name).context("GitHub sent an unexpected answer. Try again later.")?;
    let build = &ctx.config.build;
    let included = match &build.commit {
        // Only sent when the version numbers don't answer it
        Some(commit) if build.version.is_none() && !at_least(build.base_version.as_deref(), version) => {
            // Turned off while GitHub was answering: nothing more goes out
            if !enabled(ctx).await? {
                bail!("Update checks were turned off.");
            }
            includes(ctx, &release.tag_name, commit).await?
        }
        _ => None,
    };
    Ok(Latest {
        version: version.to_string(),
        released_at: release.published_at,
        checked_at: Utc::now(),
        commit: build.commit.clone(),
        included,
    })
}

/// Asks GitHub, stores the answer and queues an alert for a new release. Does nothing while checks are
/// off. Returns false when GitHub could not be asked; the reason is then part of [`status`].
pub async fn check(ctx: &AppCtx) -> anyhow::Result<bool> {
    let _running = ctx.ext.updates.running.lock().await;
    if !enabled(ctx).await? {
        return Ok(true);
    }
    let failed_before = ctx.ext.updates.error.lock().is_some();
    if !failed_before
        && let Some(l) = stored(ctx).await?
        && evaluate(&ctx.config.build, &l) != Status::Pending
        && (0..REUSE_SECS).contains(&(Utc::now() - l.checked_at).num_seconds())
    {
        return Ok(true);
    }
    let result = fetch(ctx).await;
    // Turned off while GitHub was answering
    if !enabled(ctx).await? {
        return Ok(true);
    }
    let latest = match result {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!("Update check failed: {e:#}");
            *ctx.ext.updates.error.lock() = Some(e.to_string());
            return Ok(false);
        }
    };
    settings::upsert(&ctx.db, RESULT_KEY, &serde_json::to_string(&latest)?).await?;
    *ctx.ext.updates.error.lock() = None;
    if evaluate(&ctx.config.build, &latest) == Status::Available {
        let build = &ctx.config.build;
        let running = match (&build.version, &build.commit) {
            (Some(v), _) => format!("This server runs v{v}."),
            (None, Some(c)) => format!("This server runs a build of commit {c}, which doesn't include it."),
            (None, None) => "This server runs an older build.".into(),
        };
        // The alert service sends this message once per rule, so it must only change with the release
        ctx.alerts.enqueue(
            "AppUpdateAvailable",
            format!("MikroNet v{} is available", latest.version),
            Some(latest.version.clone()),
            Some(format!("{running}\nRelease notes: {}", release_url(&latest.version))),
            Some("MikroNet update available".into()),
            None,
        );
    }
    Ok(true)
}

pub async fn run(ctx: AppCtx) {
    tokio::time::sleep(Duration::from_secs(60)).await;
    loop {
        let ok = check(&ctx).await.unwrap_or_else(|e| {
            tracing::warn!("Update check failed: {e:#}");
            false
        });
        tokio::time::sleep(if ok { INTERVAL } else { RETRY }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(version: Option<&str>, commit: Option<&str>, base: Option<&str>) -> BuildInfo {
        let s = |v: Option<&str>| v.map(str::to_string);
        BuildInfo { version: s(version), commit: s(commit), base_version: s(base) }
    }

    fn latest(commit: Option<&str>, included: Option<bool>) -> Latest {
        Latest { version: "1.2.0".into(), released_at: None, checked_at: Utc::now(), commit: commit.map(str::to_string), included }
    }

    #[test]
    fn a_release_build_goes_by_its_version() {
        for (v, expected) in [
            ("1.1.9", Status::Available),
            ("1.2.0-rc.1", Status::Available),
            ("1.2.0", Status::Current),
            ("1.10.0", Status::Current),
            ("1.3.0-rc.1", Status::Current),
        ] {
            assert_eq!(evaluate(&build(Some(v), None, None), &latest(None, None)), expected, "{v}");
        }
    }

    #[test]
    fn another_build_goes_by_its_commit() {
        let b = build(None, Some("abc1234"), Some("1.1.0"));
        assert_eq!(evaluate(&b, &latest(Some("abc1234"), Some(true))), Status::Current);
        assert_eq!(evaluate(&b, &latest(Some("abc1234"), Some(false))), Status::Available);
        // The answer is about an earlier build
        assert_eq!(evaluate(&b, &latest(Some("fff1234"), Some(true))), Status::Pending);
    }

    #[test]
    fn a_commit_github_does_not_know_goes_by_the_release_it_is_based_on() {
        let l = latest(Some("abc1234"), None);
        assert_eq!(evaluate(&build(None, Some("abc1234"), Some("1.1.0")), &l), Status::Available);
        assert_eq!(evaluate(&build(None, Some("abc1234"), Some("1.2.0")), &l), Status::Current);
        assert_eq!(evaluate(&build(None, Some("abc1234"), None), &l), Status::Unknown);
        assert_eq!(evaluate(&build(None, None, None), &latest(None, None)), Status::Unknown);
    }

    #[test]
    fn only_plain_version_tags_are_accepted() {
        assert_eq!(version_of("v1.2.0"), Some("1.2.0"));
        assert_eq!(version_of("1.2.0-rc.1"), Some("1.2.0-rc.1"));
        for bad in ["", "v", "latest", "v1", "v1.2.0/../x", "v1.2.0?x", "v1.2.0 <b>", &format!("v1.2.{}", "0".repeat(50))] {
            assert_eq!(version_of(bad), None, "{bad}");
        }
    }
}
