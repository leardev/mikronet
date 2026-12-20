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
}
