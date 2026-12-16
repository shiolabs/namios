//! Minimal iCalendar (RFC 5545) parser: time zones, recurrence, meeting links.
//! Times are seconds: Unix (UTC), or "local seconds" (wall-clock time counted as if UTC).
//! Days are days since 1970-01-01.

use std::collections::HashMap;

pub const DAY: i64 = 86_400;

// ---- Lines and components ----

/// `value` is raw; use `unescape` for text values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prop {
    pub name: String,
    pub params: Vec<(String, String)>,
    pub value: String,
}

impl Prop {
    pub fn param(&self, key: &str) -> Option<&str> {
        self.params.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comp {
    pub kind: String,
    pub props: Vec<Prop>,
    pub subs: Vec<Comp>,
}

impl Comp {
    pub fn get(&self, name: &str) -> Option<&Prop> {
        self.props.iter().find(|p| p.name == name)
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Prop> + 'a {
        self.props.iter().filter(move |p| p.name == name)
    }

    /// "" if absent.
    pub fn text(&self, name: &str) -> String {
        self.get(name).map(|p| unescape(&p.value)).unwrap_or_default()
    }

    pub fn events(&self) -> Vec<&Comp> {
        let mut found = Vec::new();
        if self.kind == "VEVENT" {
            found.push(self);
        }
        for s in &self.subs {
            found.extend(s.events());
        }
        found
    }
}

/// Joins folded continuation lines.
pub fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(rest) = line.strip_prefix([' ', '\t']) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        if !line.is_empty() {
            lines.push(line.to_string());
        }
    }
    lines
}

/// `NAME;PARAM=a;OTHER="b:c":value`; colons inside quotes are not separators.
pub fn prop_of(line: &str) -> Option<Prop> {
    let mut quoted = false;
    let mut colon = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => {
                colon = Some(i);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut parts = Vec::new();
    let (mut start, mut quoted) = (0, false);
    for (i, c) in head.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                parts.push(&head[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&head[start..]);
    let name = parts.first()?.trim().to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let params = parts[1..].iter().filter_map(|p| p.split_once('=')).map(|(k, v)| (k.trim().to_ascii_uppercase(), v.trim().trim_matches('"').to_string())).collect();
    Some(Prop { name, params, value: value.to_string() })
}

/// Accepts a bare VEVENT, as EDS returns them.
pub fn parse(text: &str) -> Vec<Comp> {
    let mut top = Vec::new();
    let mut stack: Vec<Comp> = Vec::new();
    for line in unfold(text) {
        let Some(prop) = prop_of(&line) else { continue };
        match prop.name.as_str() {
            "BEGIN" => stack.push(Comp { kind: prop.value.trim().to_ascii_uppercase(), ..Default::default() }),
            "END" => {
                let Some(done) = stack.pop() else { continue };
                match stack.last_mut() {
                    Some(parent) => parent.subs.push(done),
                    None => top.push(done),
                }
            }
            _ => {
                if let Some(c) = stack.last_mut() {
                    c.props.push(prop);
                }
            }
        }
    }
    // Truncated input: keep the unterminated components.
    while let Some(done) = stack.pop() {
        match stack.last_mut() {
            Some(parent) => parent.subs.push(done),
            None => top.push(done),
        }
    }
    top
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

// ---- Days and times ----

/// Howard Hinnant's algorithm.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { yoe + era * 400 + 1 } else { yoe + era * 400 }, m, d)
}

/// Monday = 0.
pub fn weekday(days: i64) -> u32 {
    (days + 3).rem_euclid(7) as u32
}

pub fn days_in_month(y: i64, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// DATE in days, floating or zoned DATE-TIME in local seconds, or UTC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Time {
    Date(i64),
    Local(i64),
    Utc(i64),
}

/// TZID is None for floating times and dates.
#[derive(Clone, Debug, PartialEq)]
pub struct Stamp {
    pub time: Time,
    pub tzid: Option<String>,
}

pub fn time_of(value: &str) -> Option<Time> {
    let v = value.trim();
    let num = |a: usize, b: usize| v.get(a..b).filter(|s| s.bytes().all(|c| c.is_ascii_digit())).and_then(|s| s.parse::<i64>().ok());
    let (y, m, d) = (num(0, 4)?, num(4, 6)?, num(6, 8)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = days_from_civil(y, m as u32, d as u32);
    if v.len() == 8 {
        return Some(Time::Date(days));
    }
    if v.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let (h, mi, s) = (num(9, 11)?, num(11, 13)?, num(13, 15).unwrap_or(0));
    let secs = days * DAY + h * 3600 + mi * 60 + s;
    Some(if v.ends_with(['Z', 'z']) { Time::Utc(secs) } else { Time::Local(secs) })
}

/// EXDATE and RDATE may list several.
pub fn stamps(p: &Prop) -> Vec<Stamp> {
    let tzid = p.param("TZID").map(str::to_string);
    p.value.split(',').filter_map(|v| time_of(v)).map(|time| Stamp { time, tzid: if matches!(time, Time::Local(_)) { tzid.clone() } else { None } }).collect()
}

pub fn stamp(p: &Prop) -> Option<Stamp> {
    stamps(p).into_iter().next()
}

/// "+0100", "-0530", "+005328" into seconds.
pub fn offset_of(s: &str) -> Option<i32> {
    let s = s.trim();
    let sign = match s.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits = &s[1..];
    let n = |a: usize, b: usize| digits.get(a..b).and_then(|x| x.parse::<i32>().ok());
    Some(sign * (n(0, 2)? * 3600 + n(2, 4)? * 60 + n(4, 6).unwrap_or(0)))
}

pub fn duration_of(s: &str) -> Option<i64> {
    let s = s.trim();
    let (sign, rest) = match s.as_bytes().first()? {
        b'-' => (-1, &s[1..]),
        b'+' => (1, &s[1..]),
        _ => (1, s),
    };
    let rest = rest.strip_prefix('P')?;
    let (mut total, mut number, mut in_time) = (0i64, String::new(), false);
    for c in rest.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' => number.push(c),
            unit => {
                let n: i64 = number.parse().ok()?;
                number.clear();
                total += n * match (unit, in_time) {
                    ('W', _) => 7 * DAY,
                    ('D', _) => DAY,
                    ('H', true) => 3600,
                    ('M', true) => 60,
                    ('S', true) => 1,
                    _ => return None,
                };
            }
        }
    }
    Some(sign * total)
}

// ---- Time zones ----

/// (UTC start, offset) transitions; `before` applies before the first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Zone {
    pub changes: Vec<(i64, i32)>,
    pub before: i32,
}

impl Zone {
    pub fn fixed(offset: i32) -> Zone {
        Zone { changes: Vec::new(), before: offset }
    }

    pub fn offset_at(&self, utc: i64) -> i32 {
        match self.changes.partition_point(|(at, _)| *at <= utc) {
            0 => self.before,
            i => self.changes[i - 1].1,
        }
    }

    /// A skipped spring time maps as if no change; a repeated autumn time maps to its first occurrence.
    pub fn to_utc(&self, local: i64) -> i64 {
        let first = self.offset_at(local - self.offset_at(local) as i64 - 86_400 / 2);
        let guess = local - first as i64;
        if self.offset_at(guess) == first {
            return guess;
        }
        let then = local - self.offset_at(guess) as i64;
        if self.offset_at(then) as i64 == local - then { then } else { guess }
    }

    pub fn to_local(&self, utc: i64) -> i64 {
        utc + self.offset_at(utc) as i64
    }
}

const ZONES_UNTIL: i64 = 2045;

pub fn zone_from_vtimezone(tz: &Comp) -> Zone {
    let upto = days_from_civil(ZONES_UNTIL, 12, 31) * DAY;
    let mut changes: Vec<(i64, i32, i32)> = Vec::new();
    for o in tz.subs.iter().filter(|s| s.kind == "STANDARD" || s.kind == "DAYLIGHT") {
        let (Some(from), Some(to)) = (o.get("TZOFFSETFROM").and_then(|p| offset_of(&p.value)), o.get("TZOFFSETTO").and_then(|p| offset_of(&p.value))) else { continue };
        let Some(start) = o.get("DTSTART").and_then(|p| time_of(&p.value)) else { continue };
        let start = match start {
            Time::Local(s) | Time::Utc(s) => s,
            Time::Date(d) => d * DAY,
        };
        let mut onsets = vec![start];
        for r in o.all("RRULE").filter_map(|p| rule_of(&p.value)) {
            // UNTIL is UTC: convert with TZOFFSETFROM.
            let until = r.until.map(|u| match u {
                Time::Utc(s) => s + from as i64,
                Time::Local(s) => s,
                Time::Date(d) => d * DAY + DAY - 1,
            });
            onsets.extend(expand(&r, start.div_euclid(DAY), start.rem_euclid(DAY), until, i64::MIN, upto, 400));
        }
        for p in o.all("RDATE") {
            onsets.extend(stamps(p).into_iter().map(|s| match s.time {
                Time::Local(t) | Time::Utc(t) => t,
                Time::Date(d) => d * DAY,
            }));
        }
        changes.extend(onsets.into_iter().map(|local| (local - from as i64, from, to)));
    }
    changes.sort_by_key(|c| c.0);
    changes.dedup_by_key(|c| c.0);
    let before = changes.first().map_or(0, |c| c.1);
    Zone { changes: changes.into_iter().map(|(at, _, to)| (at, to)).collect(), before }
}

/// Extended by the footer's POSIX rule for later years.
pub fn zone_from_tzif(bytes: &[u8]) -> Option<Zone> {
    if bytes.get(0..4)? != b"TZif" {
        return None;
    }
    let version = *bytes.get(4)?;
    let be32 = |b: &[u8], at: usize| -> Option<u32> { Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?)) };
    let counts = |at: usize| -> Option<[usize; 6]> {
        let mut c = [0usize; 6];
        for (i, slot) in c.iter_mut().enumerate() {
            *slot = be32(bytes, at + 20 + 4 * i)? as usize;
        }
        Some(c)
    };
    // isutcnt, isstdcnt, leapcnt, timecnt, typecnt, charcnt
    let [isut, isstd, leap, timecnt, typecnt, charcnt] = counts(0)?;
    let v1_len = timecnt * 4 + timecnt + typecnt * 6 + charcnt + leap * 8 + isstd + isut;
    let (base, wide) = if version >= b'2' { (44 + v1_len, true) } else { (0, false) };
    let [isut, isstd, leap, timecnt, typecnt, charcnt] = counts(base)?;
    let tsize = if wide { 8 } else { 4 };
    let mut at = base + 44;
    let mut times = Vec::with_capacity(timecnt);
    for i in 0..timecnt {
        let b = bytes.get(at + i * tsize..at + (i + 1) * tsize)?;
        times.push(if wide { i64::from_be_bytes(b.try_into().ok()?) } else { i32::from_be_bytes(b.try_into().ok()?) as i64 });
    }
    at += timecnt * tsize;
    let idx: Vec<usize> = bytes.get(at..at + timecnt)?.iter().map(|b| *b as usize).collect();
    at += timecnt;
    let mut types = Vec::with_capacity(typecnt);
    for i in 0..typecnt {
        let b = bytes.get(at + i * 6..at + i * 6 + 6)?;
        types.push(i32::from_be_bytes(b[0..4].try_into().ok()?));
    }
    at += typecnt * 6 + charcnt + leap * (tsize + 4) + isstd + isut;
    let mut changes: Vec<(i64, i32)> = times.iter().zip(&idx).filter_map(|(t, i)| Some((*t, *types.get(*i)?))).collect();
    let before = *types.first()?;
    if wide && let Some(footer) = bytes.get(at..).and_then(|f| std::str::from_utf8(f).ok()) {
        let rule = footer.trim_matches('\n').lines().next().unwrap_or("");
        if let Some(posix) = posix_tz(rule) {
            let last = changes.last().map_or(i64::MIN, |c| c.0);
            let from_year = if last == i64::MIN { 1970 } else { civil_from_days(last.div_euclid(DAY)).0 };
            match posix.dst {
                None => {
                    if changes.last().is_none_or(|c| c.1 != posix.std) {
                        changes.push((last.max(0), posix.std));
                    }
                }
                Some((dst, start, end)) => {
                    for y in from_year..=ZONES_UNTIL {
                        let starts = posix_day(y, start.0) * DAY + start.1 - posix.std as i64;
                        let ends = posix_day(y, end.0) * DAY + end.1 - dst as i64;
                        for (t, o) in [(starts, dst), (ends, posix.std)] {
                            if t > last {
                                changes.push((t, o));
                            }
                        }
                    }
                    changes.sort_by_key(|c| c.0);
                }
            }
        }
    }
    Some(Zone { changes, before })
}

/// E.g. "CET-1CEST,M3.5.0,M10.5.0/3".
#[derive(Debug, PartialEq)]
struct Posix {
    std: i32,
    /// ((month, week, weekday), seconds after local midnight).
    dst: Option<(i32, ((u32, u32, u32), i64), ((u32, u32, u32), i64))>,
}

fn posix_tz(s: &str) -> Option<Posix> {
    let mut rest = s;
    let name = |rest: &mut &str| -> Option<()> {
        if let Some(r) = rest.strip_prefix('<') {
            let end = r.find('>')?;
            *rest = &r[end + 1..];
        } else {
            let end = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
            if end < 3 {
                return None;
            }
            *rest = &rest[end..];
        }
        Some(())
    };
    let clock = |rest: &mut &str| -> Option<i64> {
        let end = rest.find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '+' || c == '-')).unwrap_or(rest.len());
        let (t, r) = rest.split_at(end);
        *rest = r;
        let (sign, t) = match t.as_bytes().first()? {
            b'-' => (-1, &t[1..]),
            b'+' => (1, &t[1..]),
            _ => (1, t),
        };
        let mut parts = t.split(':').map(|p| p.parse::<i64>());
        let h = parts.next()?.ok()?;
        let m = parts.next().map_or(Some(0), |p| p.ok())?;
        let sec = parts.next().map_or(Some(0), |p| p.ok())?;
        Some(sign * (h * 3600 + m * 60 + sec))
    };
    name(&mut rest)?;
    // POSIX offsets are inverted: CET-1 is UTC+1.
    let std = -clock(&mut rest)? as i32;
    if rest.is_empty() {
        return Some(Posix { std, dst: None });
    }
    name(&mut rest)?;
    let dst = if rest.starts_with(',') { std + 3600 } else { -clock(&mut rest)? as i32 };
    let when = |rest: &mut &str| -> Option<((u32, u32, u32), i64)> {
        *rest = rest.strip_prefix(",M")?;
        let end = rest.find([',', '/']).unwrap_or(rest.len());
        let mut nums = rest[..end].split('.').map(|n| n.parse::<u32>().ok());
        let (m, w, d) = (nums.next()??, nums.next()??, nums.next()??);
        *rest = &rest[end..];
        let at = if let Some(r) = rest.strip_prefix('/') {
            *rest = r;
            clock(rest)?
        } else {
            7200
        };
        Some(((m, w, d), at))
    };
    let start = when(&mut rest)?;
    let end = when(&mut rest)?;
    Some(Posix { std, dst: Some((dst, start, end)) })
}

/// "M3.5.0" is the last Sunday of March.
fn posix_day(y: i64, (m, w, d): (u32, u32, u32)) -> i64 {
    let first = days_from_civil(y, m, 1);
    // POSIX weekdays start at Sunday = 0.
    let want = (d + 6) % 7;
    let mut day = first + ((want + 7 - weekday(first)) % 7) as i64 + 7 * (w.max(1) as i64 - 1);
    while day >= first + days_in_month(y, m) as i64 {
        day -= 7;
    }
    day
}

/// "/freeassociation.sourceforge.net/Europe/Copenhagen" becomes "Europe/Copenhagen".
pub fn olson(tzid: &str) -> &str {
    let t = tzid.trim();
    if let Some((_, after)) = t.split_once("freeassociation.sourceforge.net/") {
        return after.trim_start_matches("Tzfile/");
    }
    t.trim_start_matches('/')
}

pub fn system_zone(name: &str) -> Option<Zone> {
    let name = olson(name);
    if name.is_empty() || name.contains("..") || name.starts_with('/') || !name.chars().all(|c| c.is_ascii_alphanumeric() || "/_-+".contains(c)) {
        return None;
    }
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("TZDIR").map(std::path::PathBuf::from).into_iter().collect();
    dirs.extend(["/etc/zoneinfo", "/usr/share/zoneinfo", "/run/current-system/sw/share/zoneinfo"].map(std::path::PathBuf::from));
    dirs.iter().find_map(|d| zone_from_tzif(&std::fs::read(d.join(name)).ok()?))
}

/// `here` is for floating times and dates.
#[derive(Clone, Debug, Default)]
pub struct Zones {
    pub here: Zone,
    pub known: HashMap<String, Zone>,
}

impl Zones {
    pub fn of(&self, tzid: Option<&str>) -> &Zone {
        tzid.and_then(|t| self.known.get(t).or_else(|| self.known.get(olson(t)))).unwrap_or(&self.here)
    }

    pub fn learn(&mut self, comps: &[Comp]) {
        for c in comps {
            if c.kind == "VTIMEZONE"
                && let Some(id) = c.get("TZID").map(|p| p.value.trim().to_string())
            {
                self.known.entry(id).or_insert_with(|| zone_from_vtimezone(c));
            }
            self.learn(&c.subs);
        }
    }

    pub fn unknown(&self, comps: &[Comp]) -> Vec<String> {
        let mut found = Vec::new();
        for e in comps.iter().flat_map(|c| c.events()) {
            for p in &e.props {
                if let Some(t) = p.param("TZID")
                    && !self.known.contains_key(t)
                    && !found.iter().any(|f| f == t)
                {
                    found.push(t.to_string());
                }
            }
        }
        found
    }
}

// ---- Recurrence ----

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
    /// HOURLY and finer: only the first occurrence is used.
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    pub freq: Freq,
    pub interval: i64,
    pub count: Option<u32>,
    pub until: Option<Time>,
    /// (ordinal in the month or year, 0 for every; weekday, Monday = 0).
    pub by_day: Vec<(i32, u32)>,
    pub by_month_day: Vec<i32>,
    pub by_month: Vec<u32>,
    pub by_set_pos: Vec<i32>,
    pub wkst: u32,
}

fn weekday_of(s: &str) -> Option<u32> {
    Some(match s {
        "MO" => 0,
        "TU" => 1,
        "WE" => 2,
        "TH" => 3,
        "FR" => 4,
        "SA" => 5,
        "SU" => 6,
        _ => return None,
    })
}

pub fn rule_of(s: &str) -> Option<Rule> {
    let mut r = Rule { interval: 1, ..Default::default() };
    let mut freq = None;
    for part in s.trim().split(';') {
        let Some((k, v)) = part.split_once('=') else { continue };
        let v = v.trim().to_ascii_uppercase();
        let ints = |v: &str| v.split(',').filter_map(|n| n.trim().parse::<i32>().ok()).collect::<Vec<_>>();
        match k.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                freq = Some(match v.as_str() {
                    "DAILY" => Freq::Daily,
                    "WEEKLY" => Freq::Weekly,
                    "MONTHLY" => Freq::Monthly,
                    "YEARLY" => Freq::Yearly,
                    _ => Freq::Other,
                })
            }
            "INTERVAL" => r.interval = v.parse::<i64>().ok().filter(|n| *n > 0).unwrap_or(1),
            "COUNT" => r.count = v.parse().ok(),
            "UNTIL" => r.until = time_of(&v),
            "BYDAY" => {
                r.by_day = v
                    .split(',')
                    .filter_map(|d| {
                        let d = d.trim();
                        let (n, w) = d.split_at(d.len().checked_sub(2)?);
                        Some((if n.is_empty() || n == "+" { 0 } else { n.trim_start_matches('+').parse().ok()? }, weekday_of(w)?))
                    })
                    .collect()
            }
            "BYMONTHDAY" => r.by_month_day = ints(&v).into_iter().filter(|d| *d != 0 && d.abs() <= 31).collect(),
            "BYMONTH" => r.by_month = ints(&v).into_iter().filter(|m| (1..=12).contains(m)).map(|m| m as u32).collect(),
            "BYSETPOS" => r.by_set_pos = ints(&v).into_iter().filter(|p| *p != 0).collect(),
            "WKST" => r.wkst = weekday_of(&v).unwrap_or(0),
            _ => {}
        }
    }
    r.freq = freq?;
    Some(r)
}

/// `default` is used without BYMONTHDAY or BYDAY.
fn month_days(y: i64, m: u32, r: &Rule, default: u32) -> Vec<i64> {
    let n = days_in_month(y, m) as i32;
    let first = days_from_civil(y, m, 1);
    let by_dom: Vec<i32> = r.by_month_day.iter().map(|d| if *d < 0 { n + 1 + d } else { *d }).filter(|d| (1..=n).contains(d)).collect();
    let mut by_wd: Vec<i32> = Vec::new();
    for (ord, wd) in &r.by_day {
        let firsts = (*wd + 7 - weekday(first)) % 7;
        let all: Vec<i32> = (0..).map(|k| 1 + firsts as i32 + 7 * k).take_while(|d| *d <= n).collect();
        match *ord {
            0 => by_wd.extend(all),
            o if o > 0 => by_wd.extend(all.get(o as usize - 1)),
            o => by_wd.extend(all.len().checked_sub(o.unsigned_abs() as usize).and_then(|i| all.get(i))),
        }
    }
    let mut days: Vec<i32> = match (by_dom.is_empty(), r.by_day.is_empty()) {
        (false, false) => by_dom.into_iter().filter(|d| by_wd.contains(d)).collect(),
        (false, true) => by_dom,
        (true, false) => by_wd,
        (true, true) => (default as i32 <= n).then_some(default as i32).into_iter().collect(),
    };
    days.sort_unstable();
    days.dedup();
    days.into_iter().map(|d| first + d as i64 - 1).collect()
}

fn set_pos(mut days: Vec<i64>, r: &Rule) -> Vec<i64> {
    days.sort_unstable();
    days.dedup();
    if r.by_set_pos.is_empty() {
        return days;
    }
    let n = days.len() as i32;
    let mut picked: Vec<i64> = r.by_set_pos.iter().filter_map(|p| days.get((if *p > 0 { p - 1 } else { n + p }) as usize).copied()).collect();
    picked.sort_unstable();
    picked.dedup();
    picked
}

/// Local seconds; the first always counts toward COUNT. Returns those at or after `from`, at most `most`.
pub fn expand(r: &Rule, first_day: i64, time_of_day: i64, until: Option<i64>, from: i64, upto: i64, most: usize) -> Vec<i64> {
    let mut out = Vec::new();
    let mut counted: u32 = 0;
    let keep = |local: i64, out: &mut Vec<i64>| {
        if local >= from {
            out.push(local);
        }
    };
    let past = |local: i64| until.is_some_and(|u| local > u) || local > upto;
    if past(first_day * DAY + time_of_day) {
        return out;
    }
    keep(first_day * DAY + time_of_day, &mut out);
    counted += 1;
    if r.freq == Freq::Other || r.count.is_some_and(|c| counted >= c) {
        return out;
    }
    let (fy, fm, fd) = civil_from_days(first_day);
    let week_start = first_day - ((weekday(first_day) + 7 - r.wkst) % 7) as i64;
    let in_month = |day: i64| r.by_month.is_empty() || r.by_month.contains(&civil_from_days(day).1);
    // Covers a daily event from 40+ years ago; bounds rules that never match.
    for k in 0..20_000i64 {
        let step = k * r.interval;
        let days: Vec<i64> = match r.freq {
            Freq::Daily => {
                let d = first_day + step;
                let (y, m, dom) = civil_from_days(d);
                let n = days_in_month(y, m) as i32;
                let dom_ok = r.by_month_day.is_empty() || r.by_month_day.iter().any(|x| if *x < 0 { n + 1 + x == dom as i32 } else { *x == dom as i32 });
                let wd_ok = r.by_day.is_empty() || r.by_day.iter().any(|(_, w)| *w == weekday(d));
                if in_month(d) && dom_ok && wd_ok { vec![d] } else { Vec::new() }
            }
            Freq::Weekly => {
                let start = week_start + 7 * step;
                let wds: Vec<u32> = if r.by_day.is_empty() { vec![weekday(first_day)] } else { r.by_day.iter().map(|(_, w)| *w).collect() };
                wds.into_iter().map(|w| start + ((w + 7 - r.wkst) % 7) as i64).filter(|d| in_month(*d)).collect()
            }
            Freq::Monthly => {
                let months = (fy * 12 + fm as i64 - 1) + step;
                let (y, m) = (months.div_euclid(12), (months.rem_euclid(12) + 1) as u32);
                if !r.by_month.is_empty() && !r.by_month.contains(&m) { Vec::new() } else { month_days(y, m, r, fd) }
            }
            Freq::Yearly => {
                let y = fy + step;
                if r.by_month.is_empty() && !r.by_day.is_empty() && r.by_month_day.is_empty() {
                    let (start, end) = (days_from_civil(y, 1, 1), days_from_civil(y + 1, 1, 1));
                    let mut found = Vec::new();
                    for (ord, wd) in &r.by_day {
                        let all: Vec<i64> = (start..end).filter(|d| weekday(*d) == *wd).collect();
                        match *ord {
                            0 => found.extend(all),
                            o if o > 0 => found.extend(all.get(o as usize - 1)),
                            o => found.extend(all.len().checked_sub(o.unsigned_abs() as usize).and_then(|i| all.get(i))),
                        }
                    }
                    found
                } else {
                    let months: Vec<u32> = if r.by_month.is_empty() { vec![fm] } else { r.by_month.clone() };
                    months.into_iter().flat_map(|m| month_days(y, m, r, fd)).collect()
                }
            }
            Freq::Other => Vec::new(),
        };
        for d in set_pos(days, r) {
            if d <= first_day {
                continue;
            }
            let local = d * DAY + time_of_day;
            if past(local) {
                return out;
            }
            keep(local, &mut out);
            counted += 1;
            if r.count.is_some_and(|c| counted >= c) || out.len() >= most {
                return out;
            }
        }
        let period_start = match r.freq {
            Freq::Daily => first_day + step,
            Freq::Weekly => week_start + 7 * step,
            Freq::Monthly => {
                let months = (fy * 12 + fm as i64 - 1) + step;
                days_from_civil(months.div_euclid(12), (months.rem_euclid(12) + 1) as u32, 1)
            }
            _ => days_from_civil(fy + step, 1, 1),
        };
        if period_start * DAY > upto || until.is_some_and(|u| period_start * DAY > u) {
            break;
        }
    }
    out
}

// ---- Events ----

/// `start` and `end` in UTC.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub uid: String,
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub what: String,
    pub place: String,
    pub link: Option<String>,
}

fn meeting_host(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    let is = |d: &str| h == d || h.ends_with(&format!(".{d}"));
    is("zoom.us") || is("zoom.com") || h == "meet.google.com" || is("teams.microsoft.com") || is("teams.live.com") || is("webex.com") || h == "meet.jit.si" || h == "8x8.vc" || is("whereby.com")
}

pub fn meeting_link_in(text: &str) -> Option<String> {
    let mut rest = text;
    while let Some(at) = rest.find("https://") {
        let tail = &rest[at..];
        let end = tail.find(|c: char| c.is_whitespace() || "<>\"'`\\|{}^".contains(c)).unwrap_or(tail.len());
        let url = tail[..end].trim_end_matches(['.', ',', ';', ')', ']', '!', '?', ':']);
        let host = url["https://".len()..].split(['/', '?', '#', ':']).next().unwrap_or("");
        if meeting_host(host) && url.len() > "https://".len() + host.len() - 1 {
            return Some(url.to_string());
        }
        rest = &tail[end.max(8)..];
    }
    None
}

/// Conference properties (Google, RFC 7986, Teams) first, then URL, LOCATION and DESCRIPTION.
pub fn meeting_link(e: &Comp) -> Option<String> {
    for name in ["X-GOOGLE-CONFERENCE", "CONFERENCE", "X-MICROSOFT-SKYPETEAMSMEETINGURL", "X-MICROSOFT-ONLINEMEETINGCONFLINK", "URL", "LOCATION", "DESCRIPTION", "X-ALT-DESC"] {
        for p in e.all(name) {
            if let Some(link) = meeting_link_in(&unescape(&p.value)) {
                return Some(link);
            }
        }
    }
    None
}

/// `me`: lower-case addresses.
pub fn declined(e: &Comp, me: &[String]) -> bool {
    e.all("ATTENDEE").any(|a| {
        let mail = a.param("EMAIL").map(str::to_string).unwrap_or_else(|| {
            let v = a.value.trim();
            v.get(..7).filter(|p| p.eq_ignore_ascii_case("mailto:")).map_or(v, |_| &v[7..]).to_string()
        });
        a.param("PARTSTAT").is_some_and(|s| s.eq_ignore_ascii_case("DECLINED")) && me.iter().any(|m| m.eq_ignore_ascii_case(mail.trim()))
    })
}

pub fn cancelled(e: &Comp) -> bool {
    e.get("STATUS").is_some_and(|s| s.value.trim().eq_ignore_ascii_case("CANCELLED"))
}

/// Floating times use `master`'s zone: Evolution writes RECURRENCE-ID and EXDATE floating.
fn instant(s: &Stamp, zones: &Zones, master: Option<&str>) -> i64 {
    match s.time {
        Time::Utc(t) => t,
        Time::Local(t) => zones.of(s.tzid.as_deref().or(master)).to_utc(t),
        Time::Date(d) => zones.here.to_utc(d * DAY),
    }
}

/// Excludes cancelled ones and ones declined by `me`.
pub fn occurrences(comps: &[Comp], zones: &Zones, me: &[String], from: i64, to: i64) -> Vec<Found> {
    let mut by_uid: HashMap<String, (Option<&Comp>, Vec<&Comp>)> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for e in comps.iter().flat_map(|c| c.events()) {
        let uid = e.text("UID");
        let entry = by_uid.entry(uid.clone()).or_insert_with(|| {
            order.push(uid.clone());
            (None, Vec::new())
        });
        if e.get("RECURRENCE-ID").is_some() {
            entry.1.push(e);
        } else if entry.0.is_none() {
            entry.0 = Some(e);
        }
    }
    let mut found = Vec::new();
    for uid in order {
        let (master, moved) = &by_uid[&uid];
        let text = |e: &Comp, name: &str| -> String {
            let t = e.text(name);
            if t.is_empty() { master.map(|m| m.text(name)).unwrap_or_default() } else { t }
        };
        let link = |e: &Comp| meeting_link(e).or_else(|| master.and_then(|m| meeting_link(m)));
        let left_out = |e: &Comp| cancelled(e) || declined(e, me) || (e.get("ATTENDEE").is_none() && master.is_some_and(|m| declined(m, me)));
        let master_tz = master.and_then(|m| m.get("DTSTART")).and_then(|p| p.param("TZID")).map(str::to_string);
        let moved_keys: Vec<i64> = moved.iter().filter_map(|e| e.get("RECURRENCE-ID").and_then(stamp)).map(|s| instant(&s, zones, master_tz.as_deref())).collect();
        if let Some(m) = master
            && !left_out(m)
            && let Some(start) = m.get("DTSTART").and_then(stamp)
        {
            let all_day = matches!(start.time, Time::Date(_));
            let zone = zones.of(start.tzid.as_deref());
            // UTC and dates use the local zone.
            let (zone, first_local) = match start.time {
                Time::Date(d) => (&zones.here, d * DAY),
                Time::Local(t) => (zone, t),
                Time::Utc(t) => (&zones.here, zones.here.to_local(t)),
            };
            let first_utc = if all_day { zones.here.to_utc(first_local) } else { zone.to_utc(first_local) };
            let length = match (m.get("DTEND").and_then(stamp), m.get("DURATION").and_then(|p| duration_of(&p.value))) {
                (Some(end), _) => match (end.time, all_day) {
                    (Time::Date(d), true) => (d - first_local.div_euclid(DAY)) * DAY,
                    _ => instant(&end, zones, None) - first_utc,
                },
                (None, Some(d)) => d,
                (None, None) => if all_day { DAY } else { 0 },
            }
            .max(0);
            let window_from = zone.to_local(from) - length - 2 * DAY;
            let window_to = zone.to_local(to) + 2 * DAY;
            let mut starts: Vec<i64> = Vec::new();
            let rules: Vec<Rule> = m.all("RRULE").filter_map(|p| rule_of(&p.value)).collect();
            if rules.is_empty() {
                starts.push(first_local);
            }
            for r in &rules {
                let until = r.until.map(|u| match u {
                    Time::Utc(t) => zone.to_local(t),
                    Time::Local(t) => t,
                    Time::Date(d) => d * DAY + DAY - 1,
                });
                starts.extend(expand(r, first_local.div_euclid(DAY), first_local.rem_euclid(DAY), until, window_from, window_to, 2000));
            }
            for p in m.all("RDATE") {
                for s in stamps(p) {
                    starts.push(match s.time {
                        Time::Date(d) => d * DAY + if all_day { 0 } else { first_local.rem_euclid(DAY) },
                        _ => zone.to_local(instant(&s, zones, master_tz.as_deref())),
                    });
                }
            }
            starts.sort_unstable();
            starts.dedup();
            let mut skip_utc: Vec<i64> = Vec::new();
            let mut skip_days: Vec<i64> = Vec::new();
            for p in m.all("EXDATE") {
                for s in stamps(p) {
                    match s.time {
                        Time::Date(d) => skip_days.push(d),
                        _ => skip_utc.push(instant(&s, zones, master_tz.as_deref())),
                    }
                }
            }
            for local in starts {
                let utc = if all_day { zones.here.to_utc(local) } else { zone.to_utc(local) };
                if skip_utc.contains(&utc) || skip_days.contains(&local.div_euclid(DAY)) || moved_keys.contains(&utc) {
                    continue;
                }
                let end = if all_day { zones.here.to_utc(local + length) } else { utc + length };
                found.push(Found { uid: uid.clone(), start: utc, end, all_day, what: m.text("SUMMARY"), place: m.text("LOCATION"), link: link(m) });
            }
        }
        for e in moved {
            if left_out(e) {
                continue;
            }
            let Some(start) = e.get("DTSTART").and_then(stamp) else { continue };
            let all_day = matches!(start.time, Time::Date(_));
            let s = instant(&start, zones, master_tz.as_deref());
            let end = match (e.get("DTEND").and_then(stamp), e.get("DURATION").and_then(|p| duration_of(&p.value))) {
                (Some(end), _) => instant(&end, zones, master_tz.as_deref()),
                (None, Some(d)) => s + d,
                (None, None) => s + if all_day { DAY } else { 0 },
            };
            found.push(Found { uid: uid.clone(), start: s, end: end.max(s), all_day, what: text(e, "SUMMARY"), place: text(e, "LOCATION"), link: link(e) });
        }
    }
    found.retain(|f| if f.end > f.start { f.end > from && f.start < to } else { f.start >= from && f.start < to });
    found.sort_by_key(|f| (f.start, !f.all_day));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(y: i64, m: u32, d: u32, h: i64, mi: i64) -> i64 {
        days_from_civil(y, m, d) * DAY + h * 3600 + mi * 60
    }

    const COPENHAGEN: &str = "BEGIN:VTIMEZONE\r\nTZID:Europe/Copenhagen\r\nBEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nDTSTART:19700329T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n";
    const NEW_YORK: &str = "BEGIN:VTIMEZONE\r\nTZID:America/New_York\r\nBEGIN:DAYLIGHT\r\nDTSTART:20070311T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0400\r\nEND:DAYLIGHT\r\nBEGIN:STANDARD\r\nDTSTART:20071104T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=11;BYDAY=1SU\r\nTZOFFSETFROM:-0400\r\nTZOFFSETTO:-0500\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n";

    /// The local zone is Copenhagen.
    fn zones() -> Zones {
        let mut z = Zones::default();
        z.learn(&parse(COPENHAGEN));
        z.learn(&parse(NEW_YORK));
        z.here = z.known["Europe/Copenhagen"].clone();
        z
    }

    fn events(ics: &str, me: &[&str], from: i64, to: i64) -> Vec<Found> {
        let me: Vec<String> = me.iter().map(|s| s.to_string()).collect();
        occurrences(&parse(&format!("BEGIN:VCALENDAR\r\n{ics}END:VCALENDAR\r\n")), &zones(), &me, from, to)
    }

    fn starts(found: &[Found]) -> Vec<i64> {
        found.iter().map(|f| f.start).collect()
    }

    #[test]
    fn lines_and_components() {
        let comps = parse("BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nSUMMARY:Lunch\\, then\r\n  a walk\\nafter\r\nATTENDEE;CN=\"Doe: Jane\";PARTSTAT=DECLINED:mailto:jane@example.org\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
        let e = comps[0].events()[0];
        assert_eq!(e.text("SUMMARY"), "Lunch, then a walk\nafter");
        let a = e.get("ATTENDEE").unwrap();
        assert_eq!(a.param("cn"), Some("Doe: Jane"));
        assert_eq!(a.value, "mailto:jane@example.org");
        assert_eq!(parse("BEGIN:VEVENT\nUID:b\nEND:VEVENT\n")[0].events().len(), 1);
    }

    #[test]
    fn days_and_times() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 9)), (2026, 12, 9));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(weekday(days_from_civil(2026, 12, 9)), 2);
        assert_eq!(time_of("20261109T143000Z"), Some(Time::Utc(utc(2026, 11, 9, 14, 30))));
        assert_eq!(time_of("20261224"), Some(Time::Date(days_from_civil(2026, 12, 24))));
        assert_eq!(time_of("2026"), None);
        assert_eq!(offset_of("+005328"), Some(53 * 60 + 28));
        assert_eq!(offset_of("-0530"), Some(-(5 * 3600 + 30 * 60)));
        assert_eq!(duration_of("PT1H30M"), Some(5400));
        assert_eq!(duration_of("P1D"), Some(DAY));
        assert_eq!(duration_of("-PT15M"), Some(-900));
        assert_eq!(duration_of("P2W"), Some(14 * DAY));
    }

    #[test]
    fn time_zones_from_vtimezone() {
        let z = zones();
        let cph = &z.known["Europe/Copenhagen"];
        assert_eq!(cph.offset_at(utc(2026, 12, 9, 12, 0)), 3600);
        assert_eq!(cph.offset_at(utc(2026, 7, 1, 12, 0)), 7200);
        assert_eq!(cph.offset_at(utc(2026, 3, 29, 0, 59)), 3600);
        assert_eq!(cph.offset_at(utc(2026, 3, 29, 1, 0)), 7200);
        assert_eq!(cph.offset_at(utc(2026, 10, 25, 0, 59)), 7200);
        assert_eq!(cph.offset_at(utc(2026, 10, 25, 1, 0)), 3600);
        assert_eq!(cph.to_utc(utc(2026, 7, 1, 10, 0)), utc(2026, 7, 1, 8, 0));
        assert_eq!(cph.to_utc(utc(2026, 10, 25, 2, 30)), utc(2026, 10, 25, 0, 30));
        assert_eq!(cph.to_utc(utc(2026, 3, 29, 2, 30)), utc(2026, 3, 29, 1, 30));
        let ny = &z.known["America/New_York"];
        assert_eq!(ny.offset_at(utc(2026, 12, 9, 12, 0)), -5 * 3600);
        assert_eq!(ny.offset_at(utc(2026, 6, 9, 12, 0)), -4 * 3600);
        assert_eq!(ny.to_utc(utc(2026, 12, 9, 9, 0)), utc(2026, 12, 9, 14, 0));
        assert_eq!(olson("/freeassociation.sourceforge.net/Tzfile/Europe/Copenhagen"), "Europe/Copenhagen");
        assert!(std::ptr::eq(z.of(Some("/freeassociation.sourceforge.net/Europe/Copenhagen")), cph));
    }

    #[test]
    fn time_zones_as_eds_gives_them() {
        let tz = "BEGIN:VTIMEZONE\r\nTZID:Europe/Copenhagen\r\nX-LIC-LOCATION:Europe/Copenhagen\r\nBEGIN:STANDARD\r\nTZNAME:CET\r\nTZOFFSETFROM:+005328\r\nTZOFFSETTO:+0100\r\nDTSTART:18930401T000000\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nTZNAME:CEST\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nDTSTART:19480418T020000\r\nRDATE:19490410T020000\r\nRDATE:19800406T020000\r\nEND:DAYLIGHT\r\nBEGIN:STANDARD\r\nTZNAME:CET\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nDTSTART:19800928T030000\r\nRRULE:FREQ=YEARLY;UNTIL=19950924T010000Z;BYDAY=-1SU;BYMONTH=9\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nTZNAME:CEST\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nDTSTART:19810329T020000\r\nRRULE:FREQ=YEARLY;UNTIL=20370329T010000Z;BYDAY=-1SU;BYMONTH=3\r\nEND:DAYLIGHT\r\nBEGIN:STANDARD\r\nTZNAME:CET\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nDTSTART:19961027T030000\r\nRRULE:FREQ=YEARLY;UNTIL=20361026T010000Z;BYDAY=-1SU;BYMONTH=10\r\nEND:STANDARD\r\nBEGIN:STANDARD\r\nTZNAME:CET\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nDTSTART:20371025T030000\r\nRRULE:FREQ=YEARLY;BYDAY=-1SU;BYMONTH=10\r\nEND:STANDARD\r\nBEGIN:DAYLIGHT\r\nTZNAME:CEST\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nDTSTART:20380328T020000\r\nRRULE:FREQ=YEARLY;BYDAY=-1SU;BYMONTH=3\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n";
        let z = zone_from_vtimezone(&parse(tz)[0]);
        for (y, m, d, h, want) in [(2026, 12, 9, 12, 3600), (2026, 7, 1, 12, 7200), (1990, 9, 1, 12, 7200), (1990, 10, 1, 12, 3600), (2040, 7, 1, 12, 7200), (2040, 12, 1, 12, 3600)] {
            assert_eq!(z.offset_at(utc(y, m, d, h, 0)), want, "{y}-{m}-{d}");
        }
    }

    #[test]
    fn the_systems_own_zones() {
        // Only where zoneinfo is installed.
        if let Some(z) = system_zone("Europe/Copenhagen") {
            assert_eq!(z.offset_at(utc(2026, 12, 9, 12, 0)), 3600);
            assert_eq!(z.offset_at(utc(2026, 7, 1, 12, 0)), 7200);
            assert_eq!(z.offset_at(utc(2030, 7, 1, 12, 0)), 7200);
        }
        if let Some(z) = system_zone("America/New_York") {
            assert_eq!(z.offset_at(utc(2026, 7, 1, 12, 0)), -4 * 3600);
            assert_eq!(z.offset_at(utc(2026, 12, 1, 12, 0)), -5 * 3600);
        }
        assert!(system_zone("../../etc/passwd").is_none());
    }

    #[test]
    fn posix_rules_and_tzif() {
        let p = posix_tz("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        assert_eq!(p.std, 3600);
        assert_eq!(p.dst, Some((7200, ((3, 5, 0), 7200), ((10, 5, 0), 10800))));
        assert_eq!(posix_tz("<+07>-7"), Some(Posix { std: 7 * 3600, dst: None }));
        assert_eq!(posix_tz("EST5EDT,M3.2.0,M11.1.0").unwrap().std, -5 * 3600);
        assert_eq!(posix_day(2026, (3, 5, 0)), days_from_civil(2026, 3, 29));
        assert_eq!(posix_day(2026, (11, 1, 0)), days_from_civil(2026, 11, 1));
        // A slim TZif: no transitions, only the footer rule.
        let mut tzif = Vec::new();
        let header = |tzif: &mut Vec<u8>, typecnt: u32, charcnt: u32| {
            tzif.extend(b"TZif2");
            tzif.extend([0u8; 15]);
            for n in [0, 0, 0, 0, typecnt, charcnt] {
                tzif.extend((n as u32).to_be_bytes());
            }
        };
        header(&mut tzif, 1, 4);
        tzif.extend(3600i32.to_be_bytes());
        tzif.extend([0u8, 0]);
        tzif.extend(b"CET\0");
        header(&mut tzif, 1, 4);
        tzif.extend(3600i32.to_be_bytes());
        tzif.extend([0u8, 0]);
        tzif.extend(b"CET\0");
        tzif.extend(b"\nCET-1CEST,M3.5.0,M10.5.0/3\n");
        let z = zone_from_tzif(&tzif).unwrap();
        assert_eq!(z.offset_at(utc(2026, 12, 9, 12, 0)), 3600);
        assert_eq!(z.offset_at(utc(2026, 7, 1, 12, 0)), 7200);
        assert_eq!(z.offset_at(utc(2026, 3, 29, 1, 0)), 7200);
        assert_eq!(z.offset_at(utc(2026, 10, 25, 1, 0)), 3600);
    }

    #[test]
    fn rules_read() {
        let r = rule_of("FREQ=MONTHLY;INTERVAL=2;BYDAY=-1FR,2MO;COUNT=4;WKST=SU").unwrap();
        assert_eq!((r.freq, r.interval, r.count, r.wkst), (Freq::Monthly, 2, Some(4), 6));
        assert_eq!(r.by_day, vec![(-1, 4), (2, 0)]);
        assert_eq!(rule_of("FREQ=WEEKLY;UNTIL=20261231T225959Z").unwrap().until, Some(Time::Utc(utc(2026, 12, 31, 22, 59) + 59)));
        assert!(rule_of("INTERVAL=2").is_none());
    }

    fn days(list: &[i64]) -> Vec<(i64, u32, u32)> {
        list.iter().map(|l| civil_from_days(l.div_euclid(DAY))).collect()
    }

    #[test]
    fn what_repeats_each_day_week_month_year() {
        let first = days_from_civil(2026, 12, 1);
        let all = |s: &str, upto: (i64, u32, u32)| {
            let r = rule_of(s).unwrap();
            let until = r.until.map(|u| match u {
                Time::Utc(t) | Time::Local(t) => t,
                Time::Date(d) => d * DAY + DAY - 1,
            });
            days(&expand(&r, first, 10 * 3600, until, i64::MIN, (days_from_civil(upto.0, upto.1, upto.2) + 1) * DAY, 1000))
        };
        assert_eq!(all("FREQ=DAILY;COUNT=3", (2027, 1, 1)), vec![(2026, 12, 1), (2026, 12, 2), (2026, 12, 3)]);
        assert_eq!(all("FREQ=DAILY;INTERVAL=10", (2026, 12, 31)), vec![(2026, 12, 1), (2026, 12, 11), (2026, 12, 21), (2026, 12, 31)]);
        assert_eq!(all("FREQ=DAILY;UNTIL=20261203", (2027, 1, 1)), vec![(2026, 12, 1), (2026, 12, 2), (2026, 12, 3)]);
        assert_eq!(all("FREQ=WEEKLY;BYDAY=TU,TH", (2026, 12, 10)), vec![(2026, 12, 1), (2026, 12, 3), (2026, 12, 8), (2026, 12, 10)]);
        assert_eq!(all("FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,TU", (2026, 12, 31)), vec![(2026, 12, 1), (2026, 12, 14), (2026, 12, 15), (2026, 12, 28), (2026, 12, 29)]);
        assert_eq!(all("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR;COUNT=6", (2027, 1, 1)), vec![(2026, 12, 1), (2026, 12, 2), (2026, 12, 3), (2026, 12, 4), (2026, 12, 7), (2026, 12, 8)]);
        assert_eq!(all("FREQ=MONTHLY;COUNT=3", (2028, 1, 1)), vec![(2026, 12, 1), (2027, 1, 1), (2027, 2, 1)]);
        assert_eq!(all("FREQ=MONTHLY;BYDAY=1TU;COUNT=3", (2028, 1, 1)), vec![(2026, 12, 1), (2027, 1, 5), (2027, 2, 2)]);
        assert_eq!(all("FREQ=MONTHLY;BYDAY=-1FR;COUNT=3", (2028, 1, 1)), vec![(2026, 12, 1), (2026, 12, 25), (2027, 1, 29)]);
        assert_eq!(all("FREQ=MONTHLY;BYMONTHDAY=-1;COUNT=3", (2028, 1, 1)), vec![(2026, 12, 1), (2026, 12, 31), (2027, 1, 31)]);
        assert_eq!(all("FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=3", (2028, 1, 1)), vec![(2026, 12, 1), (2026, 12, 31), (2027, 1, 29)]);
        assert_eq!(all("FREQ=YEARLY;COUNT=3", (2030, 1, 1)), vec![(2026, 12, 1), (2027, 12, 1), (2028, 12, 1)]);
        assert_eq!(all("FREQ=YEARLY;BYMONTH=12;BYDAY=4TH;COUNT=2", (2030, 1, 1)), vec![(2026, 12, 1), (2026, 12, 24)]);
        assert_eq!(all("FREQ=YEARLY;BYMONTH=12;BYDAY=4TH;COUNT=3", (2030, 1, 1)), vec![(2026, 12, 1), (2026, 12, 24), (2027, 12, 23)]);
    }

    #[test]
    fn the_31st_and_29_february_only_when_there_is_one() {
        let first = days_from_civil(2026, 1, 31);
        let r = rule_of("FREQ=MONTHLY;COUNT=4").unwrap();
        assert_eq!(days(&expand(&r, first, 0, None, i64::MIN, i64::MAX, 100)), vec![(2026, 1, 31), (2026, 3, 31), (2026, 5, 31), (2026, 7, 31)]);
        let leap = days_from_civil(2024, 2, 29);
        let r = rule_of("FREQ=YEARLY;COUNT=2").unwrap();
        assert_eq!(days(&expand(&r, leap, 0, None, i64::MIN, i64::MAX, 100)), vec![(2024, 2, 29), (2028, 2, 29)]);
    }

    #[test]
    fn a_daily_meeting_in_its_own_zone_across_the_clocks_changing() {
        // 10:00 New York: 15:00 UTC in winter, 14:00 UTC from 8 March 2026.
        let ics = "BEGIN:VEVENT\r\nUID:standup\r\nDTSTART;TZID=America/New_York:20260301T100000\r\nDTEND;TZID=America/New_York:20260301T101500\r\nRRULE:FREQ=DAILY\r\nSUMMARY:Standup\r\nEND:VEVENT\r\n";
        let found = events(ics, &[], utc(2026, 3, 7, 0, 0), utc(2026, 3, 10, 0, 0));
        assert_eq!(starts(&found), vec![utc(2026, 3, 7, 15, 0), utc(2026, 3, 8, 14, 0), utc(2026, 3, 9, 14, 0)]);
        assert_eq!(found[0].end - found[0].start, 900);
        assert_eq!(found[0].what, "Standup");
    }

    #[test]
    fn exdates_and_a_time_moved() {
        let ics = "BEGIN:VEVENT\r\nUID:probe\r\nDTSTART;TZID=Europe/Copenhagen:20261201T100000\r\nDTEND;TZID=Europe/Copenhagen:20261201T103000\r\nRRULE:FREQ=DAILY\r\nEXDATE;TZID=Europe/Copenhagen:20261210T100000\r\nEXDATE:20261212T100000\r\nSUMMARY:Daily\r\nLOCATION:https://meet.google.com/abc-defg-hij\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:probe\r\nRECURRENCE-ID;TZID=Europe/Copenhagen:20261211T100000\r\nDTSTART;TZID=Europe/Copenhagen:20261211T150000\r\nDTEND;TZID=Europe/Copenhagen:20261211T153000\r\nSUMMARY:Moved\r\nEND:VEVENT\r\n";
        let found = events(ics, &[], utc(2026, 12, 9, 0, 0), utc(2026, 12, 14, 0, 0));
        let said: Vec<(i64, &str)> = found.iter().map(|f| (f.start, f.what.as_str())).collect();
        // The 12th's EXDATE is floating; the 11th inherits the series' link.
        assert_eq!(said, vec![(utc(2026, 12, 9, 9, 0), "Daily"), (utc(2026, 12, 11, 14, 0), "Moved"), (utc(2026, 12, 13, 9, 0), "Daily")]);
        assert_eq!(found[1].link.as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        assert_eq!(found[1].end - found[1].start, 1800);
    }

    #[test]
    fn a_time_cancelled_and_until() {
        let ics = "BEGIN:VEVENT\r\nUID:w\r\nDTSTART:20261207T090000Z\r\nDURATION:PT1H\r\nRRULE:FREQ=WEEKLY;UNTIL=20261221T090000Z\r\nSUMMARY:Weekly\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:w\r\nRECURRENCE-ID:20261214T090000Z\r\nDTSTART:20261214T090000Z\r\nSTATUS:CANCELLED\r\nEND:VEVENT\r\n";
        let found = events(ics, &[], utc(2026, 12, 1, 0, 0), utc(2027, 1, 31, 0, 0));
        assert_eq!(starts(&found), vec![utc(2026, 12, 7, 9, 0), utc(2026, 12, 21, 9, 0)]);
        assert_eq!(found[0].end - found[0].start, 3600);
    }

    #[test]
    fn all_day_events() {
        let ics = "BEGIN:VEVENT\r\nUID:d\r\nDTSTART;VALUE=DATE:20261224\r\nDTEND;VALUE=DATE:20261226\r\nSUMMARY:Holidays\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:b\r\nDTSTART;VALUE=DATE:19900310\r\nRRULE:FREQ=YEARLY\r\nSUMMARY:Birthday\r\nEND:VEVENT\r\n";
        let found = events(ics, &[], utc(2026, 12, 20, 0, 0), utc(2027, 3, 20, 0, 0));
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|f| f.all_day));
        assert_eq!(found[0].start, utc(2026, 12, 23, 23, 0));
        assert_eq!(found[0].end, utc(2026, 12, 25, 23, 0));
        assert_eq!((found[1].what.as_str(), found[1].start), ("Birthday", utc(2027, 3, 9, 23, 0)));
    }

    #[test]
    fn declined_and_cancelled_left_out() {
        let ics = "BEGIN:VEVENT\r\nUID:x\r\nDTSTART:20261210T090000Z\r\nSUMMARY:Declined\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:boss@example.org\r\nATTENDEE;CN=Ada;PARTSTAT=DECLINED:MAILTO:ada@example.org\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:y\r\nDTSTART:20261210T100000Z\r\nSUMMARY:Off\r\nSTATUS:CANCELLED\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:z\r\nDTSTART:20261210T110000Z\r\nSUMMARY:Going\r\nATTENDEE;PARTSTAT=DECLINED:mailto:someone@example.org\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:ada@example.org\r\nEND:VEVENT\r\n";
        let found = events(ics, &["ada@example.org"], utc(2026, 12, 10, 0, 0), utc(2026, 12, 11, 0, 0));
        assert_eq!(found.iter().map(|f| f.what.as_str()).collect::<Vec<_>>(), vec!["Going"]);
        assert_eq!(events(ics, &["eve@example.org"], utc(2026, 12, 10, 0, 0), utc(2026, 12, 11, 0, 0)).len(), 2);
    }

    #[test]
    fn meeting_links() {
        assert_eq!(meeting_link_in("Join: https://us02web.zoom.us/j/123?pwd=abc. Thanks").as_deref(), Some("https://us02web.zoom.us/j/123?pwd=abc"));
        assert_eq!(meeting_link_in("<https://teams.microsoft.com/l/meetup-join/19%3a>").as_deref(), Some("https://teams.microsoft.com/l/meetup-join/19%3a"));
        assert_eq!(meeting_link_in("see https://example.org/x and https://meet.jit.si/Room42").as_deref(), Some("https://meet.jit.si/Room42"));
        assert_eq!(meeting_link_in("https://acme.webex.com/meet/ada").as_deref(), Some("https://acme.webex.com/meet/ada"));
        assert_eq!(meeting_link_in("https://whereby.com/ada-room)").as_deref(), Some("https://whereby.com/ada-room"));
        assert_eq!(meeting_link_in("http://meet.google.com/abc"), None);
        assert_eq!(meeting_link_in("https://notzoom.us/j/1"), None);
        assert_eq!(meeting_link_in("https://zoom.us.evil.example/j/1"), None);
        let e = &parse("BEGIN:VEVENT\r\nDESCRIPTION:Also https://zoom.us/j/9\r\nX-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij\r\nEND:VEVENT\r\n")[0];
        assert_eq!(meeting_link(e).as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        let e = &parse("BEGIN:VEVENT\r\nLOCATION:Room 4\\, https://teams.microsoft.com/l/x\r\nEND:VEVENT\r\n")[0];
        assert_eq!(meeting_link(e).as_deref(), Some("https://teams.microsoft.com/l/x"));
    }

    #[test]
    fn the_window() {
        let ics = "BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261210T090000Z\r\nDTEND:20261210T100000Z\r\nSUMMARY:A\r\nEND:VEVENT\r\n";
        assert_eq!(events(ics, &[], utc(2026, 12, 10, 9, 30), utc(2026, 12, 11, 0, 0)).len(), 1);
        assert_eq!(events(ics, &[], utc(2026, 12, 10, 10, 0), utc(2026, 12, 11, 0, 0)).len(), 0);
    }
}
