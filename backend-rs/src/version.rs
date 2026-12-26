//! The MikroNet release this binary was built from.

use std::sync::LazyLock;

/// The release tag CI passes as APP_VERSION at build time without its "v" ("v2.1.0" → 2.1.0), or "dev"
/// for every other build, as in the frontend. Unlike the frontend, a tag with characters a version
/// can't hold also becomes "dev", so it is always safe in a header or a metrics label.
pub static APP_VERSION: LazyLock<&'static str> = LazyLock::new(|| parse(option_env!("APP_VERSION")));

fn parse(tag: Option<&str>) -> &str {
    tag.map(str::trim)
        .map(|v| v.strip_prefix(['v', 'V']).unwrap_or(v))
        .filter(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+_".contains(c)))
        .unwrap_or("dev")
}

/// Where this build comes from, for the update check.
#[derive(Debug, Clone, Default)]
pub struct BuildInfo {
    /// The release; `None` for every other build.
    pub version: Option<String>,
    /// The git commit, when the build was told (GIT_HASH).
    pub commit: Option<String>,
    /// The newest release that commit builds on (BASE_VERSION).
    pub base_version: Option<String>,
}

impl BuildInfo {
    /// `commit` and `base` are set in the image, not compiled in, so a new commit alone needs no compile.
    pub fn new(commit: Option<&str>, base: Option<&str>) -> Self {
        let release = |v: &str| Some(v.to_string()).filter(|v| v != "dev");
        BuildInfo {
            version: release(*APP_VERSION),
            // Goes into a URL. "dev" is the default for builds that aren't told
            commit: commit.map(str::trim).filter(|c| (7..=40).contains(&c.len()) && c.chars().all(|c| c.is_ascii_hexdigit())).map(str::to_string),
            base_version: release(parse(base)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        assert_eq!(parse(None), "dev");
        assert_eq!(parse(Some("")), "dev");
        assert_eq!(parse(Some(" v2.1.0 ")), "2.1.0");
        assert_eq!(parse(Some("V2.1.0")), "2.1.0");
        assert_eq!(parse(Some("2.1.0-rc.1+build_7")), "2.1.0-rc.1+build_7");
        assert_eq!(parse(Some("v")), "dev");
        assert_eq!(parse(Some("release/2.1")), "dev");
        assert_eq!(parse(Some("2.1 beta\n")), "dev");
    }

    #[test]
    fn build_info_ignores_what_is_no_commit_or_version() {
        let b = BuildInfo::new(Some("abc12345"), Some("v2.1.0"));
        assert_eq!((b.commit.as_deref(), b.base_version.as_deref()), (Some("abc12345"), Some("2.1.0")));
        for bad in ["", "dev", "abc123", "abc1234/../..", &"a".repeat(41)] {
            assert_eq!(BuildInfo::new(Some(bad), None).commit, None, "{bad}");
        }
        assert_eq!(BuildInfo::new(None, Some("")).base_version, None);
    }
}
