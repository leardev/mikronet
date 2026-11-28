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
}
