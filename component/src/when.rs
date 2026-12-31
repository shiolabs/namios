//! ISO 8601, as APIs write it, to Unix seconds (without a zone it's local time), and times as shown.

pub fn parse(s: &str) -> Option<i64> {
    let s = s.trim();
    let n = |from: usize, to: usize| s.get(from..to).filter(|p| p.bytes().all(|b| b.is_ascii_digit())).and_then(|p| p.parse::<i64>().ok());
    let sep = |at: usize, of: &[u8]| s.as_bytes().get(at).is_some_and(|b| of.contains(b));
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    if !sep(4, b"-") || !sep(7, b"-") || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let (mut h, mut min, mut sec, mut rest) = (0, 0, 0, "");
    if s.len() > 10 {
        if !sep(10, b"T t") || !sep(13, b":") {
            return None;
        }
        (h, min, rest) = (n(11, 13)?, n(14, 16)?, s.get(16..)?);
        if let Some(r) = rest.strip_prefix(':') {
            sec = r.get(..2)?.parse().ok()?;
            rest = r.get(2..)?;
            if let Some(r) = rest.strip_prefix(['.', ',']) {
                rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
            }
        }
    }
    // Days since 1970, by the civil calendar.
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let (era, yoe) = (yy.div_euclid(400), yy.rem_euclid(400));
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * mm + 2) / 5 + d - 1 - 719468;
    let utc = days * 86400 + h * 3600 + min * 60 + sec;
    match rest {
        "Z" | "z" => Some(utc),
        "" => {
            // SAFETY: a zeroed tm is valid; mktime reads and writes only it.
            unsafe {
                let mut t: libc::tm = std::mem::zeroed();
                (t.tm_year, t.tm_mon, t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec, t.tm_isdst) = ((y - 1900) as i32, (m - 1) as i32, d as i32, h as i32, min as i32, sec as i32, -1);
                Some(libc::mktime(&mut t))
            }
        }
        zone => {
            let sign = match zone.as_bytes()[0] { b'+' => 1, b'-' => -1, _ => return None };
            let digits: String = zone[1..].chars().filter(|c| *c != ':').collect();
            let v: i64 = digits.parse().ok()?;
            let (zh, zm) = if digits.len() > 2 { (v / 100, v % 100) } else { (v, 0) };
            Some(utc - sign * (zh * 3600 + zm * 60))
        }
    }
}

fn local(at: i64) -> libc::tm {
    // SAFETY: a zeroed tm is valid; localtime_r writes only it.
    unsafe {
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&at, &mut t);
        t
    }
}

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub fn day(at: i64) -> &'static str {
    DAYS[local(at).tm_wday.clamp(0, 6) as usize]
}

pub fn midnight(at: i64) -> i64 {
    let mut t = local(at);
    (t.tm_hour, t.tm_min, t.tm_sec, t.tm_isdst) = (0, 0, 0, -1);
    // SAFETY: a tm of our own.
    unsafe { libc::mktime(&mut t) }
}

/// Whether the bar's clock has 12 hours (`namios.bar.clock`): namiOS says.
pub static TWELVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 14:05, or 2:05 PM.
fn clock(hour: i32, min: i32, twelve: bool) -> String {
    if !twelve {
        return format!("{hour:02}:{min:02}");
    }
    format!("{}:{min:02} {}", (hour + 11) % 12 + 1, if hour < 12 { "AM" } else { "PM" })
}

fn clock_at(t: &libc::tm) -> String {
    clock(t.tm_hour, t.tm_min, TWELVE.load(std::sync::atomic::Ordering::Relaxed))
}

/// A time under a chart: its clock, or its date.
pub fn label(at: i64, clock: bool) -> String {
    let t = local(at);
    if clock { clock_at(&t) } else { format!("{} {}", t.tm_mday, MONTHS[t.tm_mon.clamp(0, 11) as usize]) }
}

/// 14:05 today, else 24 Dec 14:05; a day alone at its midnight.
pub fn shown(at: i64, now: i64) -> String {
    let t = local(at);
    let clock = clock_at(&t);
    if midnight(at) == midnight(now) {
        return clock;
    }
    let date = format!("{} {}", t.tm_mday, MONTHS[t.tm_mon.clamp(0, 11) as usize]);
    if (t.tm_hour, t.tm_min) == (0, 0) { date } else { format!("{date} {clock}") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_clock_has_12_or_24_hours() {
        assert_eq!([0, 9, 12, 14].map(|h| super::clock(h, 5, true)), ["12:05 AM", "9:05 AM", "12:05 PM", "2:05 PM"]);
        assert_eq!(super::clock(9, 5, false), "09:05");
    }

    #[test]
    fn times_as_apis_write_them() {
        assert_eq!(super::parse("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(super::parse("2026-12-27T14:05:00+01:00"), Some(1798376700));
        assert_eq!(super::parse("2026-12-27T14:05:00.250+0100"), Some(1798376700));
        assert_eq!(super::parse("2024-02-29T00:00Z"), Some(1709164800));
        assert_eq!((super::parse("14:05"), super::parse("2026-13-01")), (None, None));
    }
}
