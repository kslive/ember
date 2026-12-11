//! Local wall-clock formatting/parsing (libc `localtime_r` / `mktime`, the process time zone),
//! deterministic and locale-independent: agents get ISO-like `2026-12-11 14:31` strings.

use std::time::{SystemTime, UNIX_EPOCH};

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn tm_of(unix: f64) -> libc::tm {
    let t = unix.floor() as libc::time_t;
    // SAFETY: zeroed `tm` is a valid out-parameter; localtime_r is the thread-safe variant.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

/// `Thu 2026-12-11 14:31` (local time).
pub fn fmt_local(unix: f64) -> String {
    let tm = tm_of(unix);
    format!(
        "{} {:04}-{:02}-{:02} {:02}:{:02}",
        WEEKDAYS[tm.tm_wday.clamp(0, 6) as usize],
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min
    )
}

/// `14:31:05` (local time).
pub fn fmt_clock(unix: f64) -> String {
    let tm = tm_of(unix);
    format!("{:02}:{:02}:{:02}", tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// `2026-12` (local month).
pub fn fmt_month(unix: f64) -> String {
    let tm = tm_of(unix);
    format!("{:04}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1)
}

/// Weekday abbreviation (local).
pub fn weekday(unix: f64) -> &'static str {
    WEEKDAYS[tm_of(unix).tm_wday.clamp(0, 6) as usize]
}

/// UTC offset of the local zone at `unix`: `+03:00`.
pub fn fmt_utc_offset(unix: f64) -> String {
    let off = tm_of(unix).tm_gmtoff;
    let sign = if off < 0 { '-' } else { '+' };
    let a = off.unsigned_abs();
    format!("{sign}{:02}:{:02}", a / 3600, (a % 3600) / 60)
}

/// Seconds → `12:34` / `1:02:03`.
pub fn fmt_span(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    let (h, m, s) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") }
}

/// `90` / `1:30` / `01:02:03` / `1:30.5` → seconds.
pub fn parse_span(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut total = 0.0;
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    for p in &parts {
        let v: f64 = p.trim().parse().ok()?;
        if !v.is_finite() || v < 0.0 {
            return None;
        }
        total = total * 60.0 + v;
    }
    Some(total)
}

/// Local `mktime` of a calendar date/time (DST resolved by the system).
fn local_unix(year: i32, month: i32, day: i32, hour: i32, min: i32, sec: i32) -> f64 {
    // SAFETY: zeroed `tm` is valid; mktime normalises out-of-range fields.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        tm.tm_year = year - 1900;
        tm.tm_mon = month - 1;
        tm.tm_mday = day;
        tm.tm_hour = hour;
        tm.tm_min = min;
        tm.tm_sec = sec;
        tm.tm_isdst = -1;
        libc::mktime(&mut tm) as f64
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (for explicit UTC offsets).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn num(s: &str) -> Option<i32> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse().ok()).flatten()
}

/// A moment given by an agent. Returns `(start, end)` of the period it names: a date or month
/// names the whole local day / month, a date-time names one instant (`start == end`).
///
/// Accepted: `today`, `yesterday`, `YYYY-MM`, `YYYY-MM-DD`, `YYYY-MM-DD HH:MM[:SS]` (or `T`),
/// optionally suffixed `Z` / `±HH:MM` (otherwise local time).
pub fn parse_period(input: &str) -> Result<(f64, f64), String> {
    let s = input.trim();
    let bad = || format!("cannot parse date {input:?}: use YYYY-MM-DD, YYYY-MM, YYYY-MM-DD HH:MM, today or yesterday");
    let day_of = |unix: f64| {
        let tm = tm_of(unix);
        let start = local_unix(tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, 0, 0, 0);
        (start, local_unix(tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday + 1, 0, 0, 0))
    };
    match s.to_ascii_lowercase().as_str() {
        "today" => return Ok(day_of(now())),
        "yesterday" => return Ok(day_of(day_of(now()).0 - 1.0)),
        _ => {}
    }
    let (date, time) = match s.find(['T', 't', ' ']) {
        Some(i) => (&s[..i], Some(s[i + 1..].trim())),
        None => (s, None),
    };
    let dp: Vec<&str> = date.split('-').collect();
    let (y, m) = match (dp.first().and_then(|v| num(v)), dp.get(1).and_then(|v| num(v))) {
        (Some(y), Some(m)) if (1970..=9999).contains(&y) && (1..=12).contains(&m) && dp[0].len() == 4 => (y, m),
        _ => return Err(bad()),
    };
    if dp.len() == 2 {
        if time.is_some() {
            return Err(bad());
        }
        return Ok((local_unix(y, m, 1, 0, 0, 0), local_unix(y, m + 1, 1, 0, 0, 0)));
    }
    let d = match (dp.len(), dp.get(2).and_then(|v| num(v))) {
        (3, Some(d)) if (1..=31).contains(&d) => d,
        _ => return Err(bad()),
    };
    let Some(time) = time else {
        return Ok((local_unix(y, m, d, 0, 0, 0), local_unix(y, m, d + 1, 0, 0, 0)));
    };
    // Split an explicit zone suffix off the time.
    let (clock, zone) = if let Some(c) = time.strip_suffix(['Z', 'z']) {
        (c, Some(0i64))
    } else if let Some(i) = time.rfind(['+', '-']) {
        let z = &time[i + 1..];
        let zp: Vec<&str> = z.split(':').collect();
        let (zh, zm) = match zp.as_slice() {
            [h, m] => (num(h).ok_or_else(bad)?, num(m).ok_or_else(bad)?),
            [hm] if hm.len() == 4 => (num(&hm[..2]).ok_or_else(bad)?, num(&hm[2..]).ok_or_else(bad)?),
            [h] => (num(h).ok_or_else(bad)?, 0),
            _ => return Err(bad()),
        };
        let sign = if time.as_bytes()[i] == b'-' { -1 } else { 1 };
        (&time[..i], Some(sign * (zh as i64 * 3600 + zm as i64 * 60)))
    } else {
        (time, None)
    };
    let tp: Vec<&str> = clock.split(':').collect();
    let (hh, mm, ss) = match tp.as_slice() {
        [h, m] => (num(h), num(m), Some(0)),
        [h, m, s] => (num(h), num(m), num(s.split('.').next().unwrap_or(""))),
        _ => (None, None, None),
    };
    let (Some(hh), Some(mm), Some(ss)) = (hh, mm, ss) else { return Err(bad()) };
    if hh > 23 || mm > 59 || ss > 60 {
        return Err(bad());
    }
    let t = match zone {
        Some(off) => {
            (days_from_civil(y as i64, m as i64, d as i64) * 86_400 + hh as i64 * 3600 + mm as i64 * 60 + ss as i64 - off)
                as f64
        }
        None => local_unix(y, m, d, hh, mm, ss),
    };
    Ok((t, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans() {
        assert_eq!(fmt_span(9.6), "00:10");
        assert_eq!(fmt_span(3723.0), "1:02:03");
        assert_eq!(parse_span("1:30"), Some(90.0));
        assert_eq!(parse_span("01:02:03"), Some(3723.0));
        assert_eq!(parse_span("75.5"), Some(75.5));
        assert_eq!(parse_span("x"), None);
        assert_eq!(parse_span("-1"), None);
    }

    #[test]
    fn periods() {
        let (a, b) = parse_period("2026-12-11").unwrap();
        assert_eq!(fmt_local(a), "Fri 2026-12-11 00:00");
        assert!((b - a - 86_400.0).abs() <= 3600.0);
        let (a, b) = parse_period("2026-11").unwrap();
        assert!(fmt_local(a).ends_with("2026-11-01 00:00"));
        assert!(fmt_local(b).ends_with("2026-12-01 00:00"));
        let (a, b) = parse_period("2026-12-11T14:31").unwrap();
        assert_eq!(a, b);
        assert_eq!(fmt_local(a), "Fri 2026-12-11 14:31");
        let (z, _) = parse_period("2026-12-11T00:00:00Z").unwrap();
        assert_eq!(z, 1_796_947_200.0);
        let (p, _) = parse_period("2026-12-11 03:00+03:00").unwrap();
        assert_eq!(p, 1_796_947_200.0);
        assert!(parse_period("today").is_ok());
        assert!(parse_period("11.12.2026").is_err());
        assert!(parse_period("2026-13-01").is_err());
    }
}
