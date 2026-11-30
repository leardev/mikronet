//! Parsing and comparing RouterOS version strings ("7.22.3", "7.23rc2", "6.49.10").

use std::cmp::Ordering;
use std::sync::LazyLock;

use regex::Regex;

static PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(\d+)\.(\d+)(?:\.(\d+))?(?:(?:rc|beta|alpha)(\d*))?").unwrap());

pub fn parse(v: &str) -> Option<(i64, i64, i64, i64)> {
    let m = PATTERN.captures(v)?;
    let major = m.get(1)?.as_str().parse().ok()?;
    let minor = m.get(2)?.as_str().parse().ok()?;
    let patch = m.get(3).and_then(|p| p.as_str().parse().ok()).unwrap_or(0);
    let lower = v.to_lowercase();
    let pre = if m.get(4).is_some() || lower.contains("rc") || lower.contains("beta") || lower.contains("alpha") {
        m.get(4).filter(|g| !g.as_str().is_empty()).and_then(|g| g.as_str().parse().ok()).unwrap_or(0)
    } else {
        i32::MAX as i64
    };
    Some((major, minor, patch, pre))
}

pub fn compare(a: &str, b: &str) -> Ordering {
    match (parse(a), parse(b)) {
        (None, None) => Ordering::Equal,
        (None, _) => Ordering::Less,
        (_, None) => Ordering::Greater,
        (Some(x), Some(y)) => x.cmp(&y),
    }
}

pub fn latest<'a>(versions: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut best: Option<&str> = None;
    for v in versions {
        if best.is_none_or(|b| compare(v, b) == Ordering::Greater) {
            best = Some(v);
        }
    }
    best
}

pub fn is_outdated(installed: &str, latest_stable: Option<&str>, latest_lts: Option<&str>) -> bool {
    if latest_stable.is_none() && latest_lts.is_none() {
        return false;
    }
    if let Some(s) = latest_stable {
        if compare(installed, s) != Ordering::Less {
            return false;
        }
    }
    if let Some(lts) = latest_lts {
        if let (Some(i), Some(l)) = (parse(installed), parse(lts)) {
            if i.0 == l.0 && i.1 == l.1 && compare(installed, lts) != Ordering::Less {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        assert_eq!(compare("7.22.3", "7.23rc2"), Ordering::Less);
        assert_eq!(compare("7.23", "7.23rc2"), Ordering::Greater);
        assert!(!is_outdated("7.16.2", Some("7.18"), Some("7.16.2")));
        assert!(is_outdated("7.15", Some("7.18"), Some("7.16.2")));
    }

    const STABLE: i64 = i32::MAX as i64;

    #[test]
    fn parse_extracts_components() {
        let cases = [
            ("7.22.3", (7, 22, 3, STABLE)),
            ("7.23rc2", (7, 23, 0, 2)),
            ("7.23beta1", (7, 23, 0, 1)),
            ("7.23alpha3", (7, 23, 0, 3)),
            ("7.16", (7, 16, 0, STABLE)),
            ("6.49.10", (6, 49, 10, STABLE)),
        ];
        for (v, expected) in cases {
            assert_eq!(parse(v), Some(expected), "{v}");
        }
    }

    #[test]
    fn parse_invalid_returns_none() {
        assert_eq!(parse("not-a-version"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn compare_orders_correctly() {
        let cases = [
            ("7.23rc2", "7.22.3", Ordering::Greater),
            ("7.22.3", "7.22.3", Ordering::Equal),
            ("7.22.3", "7.23rc2", Ordering::Less),
            ("7.23", "7.23rc2", Ordering::Greater), // stable beats rc of the same version
            ("7.23rc2", "7.23", Ordering::Less),
            ("7.21.4", "7.22.3", Ordering::Less),
            ("7.22.3", "7.21.4", Ordering::Greater),
        ];
        for (a, b, expected) in cases {
            assert_eq!(compare(a, b), expected, "{a} vs {b}");
        }
    }

    #[test]
    fn is_outdated_detects_correctly() {
        let cases = [
            ("7.23rc2", "7.22.3", "7.21.4", false),   // rc ahead of stable
            ("7.22.3", "7.22.3", "7.21.4", false),    // matches stable
            ("7.21.4", "7.22.3", "7.21.4", false),    // matches LTS
            ("7.20", "7.22.3", "7.21.4", true),       // older than both, not on LTS branch
            ("7.22", "7.22.3", "7.21.4", true),       // below stable, not on LTS branch
            ("7.15.3", "7.22.3", "7.21.4", true),     // very old
            ("7.23beta1", "7.22.3", "7.21.4", false), // beta ahead of stable
            ("7.23rc2", "7.23", "7.15.3", true),      // testing track behind stable
            ("7.22.1", "7.23", "7.15.3", true),       // stable track but behind
            ("7.23", "7.23", "7.15.3", false),
            ("7.15.3", "7.23", "7.15.3", false),      // matches LTS branch
            ("7.15.2", "7.23", "7.15.3", true),       // on LTS branch but behind
            ("7.24rc1", "7.23", "7.15.3", false),     // testing ahead of stable
        ];
        for (installed, stable, lts, expected) in cases {
            assert_eq!(is_outdated(installed, Some(stable), Some(lts)), expected, "{installed} (stable {stable}, lts {lts})");
        }
    }
}
