//! Small text formatting helpers (sizes, rates, durations).

/// `1536` -> `1.5 KiB`. Binary units, like `docker stats`.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else if v >= 10.0 {
        format!("{v:.1} {}", UNITS[i])
    } else {
        format!("{v:.2} {}", UNITS[i])
    }
}

/// Decimal units (`1.2 GB`), the way `docker image ls` prints sizes.
pub fn bytes_si(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "kB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1000.0 && i < UNITS.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if v >= 100.0 {
        format!("{v:.0} {}", UNITS[i])
    } else if v >= 10.0 {
        format!("{v:.1} {}", UNITS[i])
    } else {
        format!("{v:.2} {}", UNITS[i])
    }
}

pub fn percent(p: f64) -> String {
    if p >= 100.0 {
        format!("{p:.0}%")
    } else {
        format!("{p:.1}%")
    }
}

/// `3725` -> `1h 2m`, `45` -> `45s`.
pub fn duration_secs(secs: u64) -> String {
    let d = secs / 86_400;
    let h = secs % 86_400 / 3600;
    let m = secs % 3600 / 60;
    let s = secs % 60;
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{s}s")
    }
}

/// "3 hours ago" style age of a unix timestamp.
pub fn age(now_unix: i64, then_unix: i64) -> String {
    let d = (now_unix - then_unix).max(0) as u64;
    let (n, unit) = if d < 60 {
        (d, "second")
    } else if d < 3600 {
        (d / 60, "minute")
    } else if d < 86_400 {
        (d / 3600, "hour")
    } else if d < 86_400 * 60 {
        (d / 86_400, "day")
    } else if d < 86_400 * 365 {
        (d / (86_400 * 30), "month")
    } else {
        (d / (86_400 * 365), "year")
    };
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Cuts a string to `max` characters, with an ellipsis.
pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Splits a Docker image reference into (name, tag): `redis:7` -> (`redis`, `7`),
/// `registry:5000/app` -> (`registry:5000/app`, `latest`), `app@sha256:..` keeps the digest as tag.
pub fn split_reference(reference: &str) -> (String, String) {
    if let Some((name, digest)) = reference.split_once('@') {
        return (name.to_string(), format!("@{digest}"));
    }
    let last_slash = reference.rfind('/').map(|i| i + 1).unwrap_or(0);
    match reference[last_slash..].rfind(':') {
        Some(i) => {
            let i = last_slash + i;
            (reference[..i].to_string(), reference[i + 1..].to_string())
        }
        None => (reference.to_string(), "latest".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_sizes() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1536), "1.50 KiB");
        assert_eq!(bytes(25 * 1024 * 1024), "25.0 MiB");
        assert_eq!(bytes(3 * 1024 * 1024 * 1024), "3.00 GiB");
        assert!(bytes(u64::MAX).ends_with("PiB"));
    }

    #[test]
    fn decimal_sizes() {
        assert_eq!(bytes_si(999), "999 B");
        assert_eq!(bytes_si(1_500_000), "1.50 MB");
        assert_eq!(bytes_si(142_000_000), "142 MB");
    }

    #[test]
    fn durations() {
        assert_eq!(duration_secs(45), "45s");
        assert_eq!(duration_secs(125), "2m 5s");
        assert_eq!(duration_secs(3725), "1h 2m");
        assert_eq!(duration_secs(90_000), "1d 1h");
    }

    #[test]
    fn ages() {
        assert_eq!(age(1000, 1000), "0 seconds ago");
        assert_eq!(age(1000, 999), "1 second ago");
        assert_eq!(age(10_000, 10_000 - 7200), "2 hours ago");
        assert_eq!(age(10_000_000, 10_000_000 - 86_400 * 3), "3 days ago");
        // Clock skew never produces negative ages.
        assert_eq!(age(10, 20), "0 seconds ago");
    }

    #[test]
    fn truncation_is_char_safe() {
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
        assert_eq!(truncate("ğüşiöç", 3), "ğü…");
    }

    #[test]
    fn references() {
        assert_eq!(split_reference("redis"), ("redis".into(), "latest".into()));
        assert_eq!(split_reference("redis:7"), ("redis".into(), "7".into()));
        assert_eq!(
            split_reference("localhost:5000/app"),
            ("localhost:5000/app".into(), "latest".into())
        );
        assert_eq!(
            split_reference("ghcr.io/o/app:1.2"),
            ("ghcr.io/o/app".into(), "1.2".into())
        );
        assert_eq!(
            split_reference("app@sha256:abc"),
            ("app".into(), "@sha256:abc".into())
        );
    }
}
