//! Calendar events from Evolution Data Server over the session D-Bus, with their colours.
//! Sources come from `Sources<n>`'s ObjectManager; calendars are read with `GetObjectList`
//! and expanded here (`ical`). Without EDS: reads the local calendar file.
//! Runs on its own thread. API: `events`, `follow` and `month`.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use zbus::blocking::Connection;
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

use crate::ical::{self, Comp, DAY, Found, Zone, Zones};
use crate::widget_data::Event;

const DATASERVER: &str = "org.gnome.evolution.dataserver.";
const SOURCE_MANAGER: &str = "/org/gnome/evolution/dataserver/SourceManager";
const FACTORY: &str = "/org/gnome/evolution/dataserver/CalendarFactory";
const SOURCE: &str = "org.gnome.evolution.dataserver.Source";
const CALENDAR_FACTORY: &str = "org.gnome.evolution.dataserver.CalendarFactory";
const CALENDAR: &str = "org.gnome.evolution.dataserver.Calendar";
const VIEW: &str = "org.gnome.evolution.dataserver.CalendarView";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// `BEHIND` includes events in progress.
const AHEAD: i64 = 8 * DAY;
const BEHIND: i64 = DAY;
const AGAIN: Duration = Duration::from_secs(30 * 60);
const SAY_AGAIN: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Shared {
    events: Vec<Event>,
    told: Vec<UnboundedSender<Vec<Event>>>,
    started: bool,
    month: Option<(i64, i64)>,
    month_events: Vec<Event>,
    month_told: Vec<UnboundedSender<Vec<Event>>>,
    /// So a newly requested month gets an immediate answer.
    found: Vec<Event>,
    wake: Option<mpsc::Sender<Heard>>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    events: Vec::new(),
    told: Vec::new(),
    started: false,
    month: None,
    month_events: Vec::new(),
    month_told: Vec::new(),
    found: Vec::new(),
    wake: None,
});

fn begin(shared: &mut Shared) {
    if !shared.started {
        shared.started = true;
        std::thread::Builder::new().name("calendar".into()).spawn(run).ok();
    }
}

/// Soonest first. Starts the thread on first call.
pub fn events() -> Vec<Event> {
    let Ok(mut s) = SHARED.lock() else { return Vec::new() };
    begin(&mut s);
    s.events.clone()
}

pub fn follow() -> UnboundedReceiver<Vec<Event>> {
    let (say, heard) = unbounded();
    if let Ok(mut s) = SHARED.lock() {
        begin(&mut s);
        let _ = say.unbounded_send(s.events.clone());
        s.told.push(say);
    }
    heard
}

/// Read while the receiver lives; a new call replaces the previous month.
pub fn month(from: i64, to: i64) -> UnboundedReceiver<Vec<Event>> {
    let (say, heard) = unbounded();
    if let Ok(mut s) = SHARED.lock() {
        begin(&mut s);
        let known = in_range(&s.found, from, to);
        let _ = say.unbounded_send(known.clone());
        s.month = Some((from, to));
        s.month_events = known;
        s.month_told = vec![say];
        if let Some(w) = &s.wake {
            let _ = w.send(Heard::Asked);
        }
    }
    heard
}

fn month_asked() -> Option<(i64, i64)> {
    SHARED.lock().ok()?.month
}

fn in_range(events: &[Event], from: i64, to: i64) -> Vec<Event> {
    events.iter().filter(|e| e.starts < to && e.ends.max(e.starts + 1) > from).cloned().collect()
}

fn span(now: i64) -> (i64, i64) {
    let (from, to) = (now - BEHIND, now + AHEAD);
    match month_asked() {
        Some((f, t)) => (from.min(f), to.max(t)),
        None => (from, to),
    }
}

fn publish(found: Vec<(Found, Option<u32>)>, now: i64) {
    let mut all: Vec<Event> = found.iter().map(|(f, colour)| crate::widget_data::event_of(f, *colour, now)).collect();
    all.sort_by_key(|e| (e.starts, !e.all_day, e.what.clone()));
    all.dedup_by(|a, b| a.starts == b.starts && a.what == b.what && a.all_day == b.all_day);
    let events = said(found.into_iter().filter(|(f, _)| f.start < now + AHEAD).collect(), now);
    let Ok(mut s) = SHARED.lock() else { return };
    if let Some((from, to)) = s.month {
        let month = in_range(&all, from, to);
        if s.month_events != month {
            s.month_events.clone_from(&month);
            s.month_told.retain(|t| t.unbounded_send(month.clone()).is_ok());
        }
        s.month_told.retain(|t| !t.is_closed());
        if s.month_told.is_empty() {
            s.month = None;
        }
    }
    s.found = all;
    if s.events == events {
        return;
    }
    s.events = events;
    let now = s.events.clone();
    s.told.retain(|t| t.unbounded_send(now.clone()).is_ok());
}

pub fn now_secs() -> i64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `TZ`, else /etc/localtime, else the current fixed offset.
pub fn here() -> Zone {
    let named = std::env::var("TZ").ok().map(|t| t.trim_start_matches(':').to_string()).filter(|t| !t.is_empty());
    named
        .and_then(|t| ical::system_zone(&t))
        .or_else(|| ical::zone_from_tzif(&std::fs::read("/etc/localtime").ok()?))
        .unwrap_or_else(|| Zone::fixed(crate::system::local_now().tm_gmtoff as i32))
}

/// Zero-length ones count up to 30 min past; at most 60.
fn said(found: Vec<(Found, Option<u32>)>, now: i64) -> Vec<Event> {
    let mut events: Vec<Event> = found
        .into_iter()
        .filter(|(f, _)| if f.end > f.start { f.end > now } else { f.start >= now - 30 * 60 })
        .map(|(f, colour)| crate::widget_data::event_of(&f, colour, now))
        .collect();
    events.sort_by_key(|e| (e.starts, !e.all_day));
    events.dedup_by(|a, b| a.starts == b.starts && a.what == b.what && a.all_day == b.all_day);
    events.truncate(60);
    events
}

fn run() {
    let mut zones: HashMap<String, Zone> = HashMap::new();
    let conn = zbus::blocking::connection::Builder::session().and_then(|b| b.method_timeout(Duration::from_secs(20)).build()).ok();
    loop {
        if let Some(conn) = &conn
            && let Some(names) = Names::find(conn)
        {
            follow_eds(conn, &names, &mut zones);
        }
        follow_file(Duration::from_secs(600));
    }
}

// ---- Without EDS: the local calendar file ----

fn follow_file(this_long: Duration) {
    let until = Instant::now() + this_long;
    let mut seen: Option<SystemTime> = None;
    let mut read_at: Option<Instant> = None;
    let mut comps = Vec::new();
    while Instant::now() < until {
        let file = crate::widget_data::calendar_file();
        let changed = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
        if changed != seen || read_at.is_none() {
            seen = changed;
            read_at = Some(Instant::now());
            comps = std::fs::read_to_string(&file).map(|t| ical::parse(&t)).unwrap_or_default();
        }
        let mut z = Zones { here: here(), known: HashMap::new() };
        z.learn(&comps);
        for id in z.unknown(&comps) {
            if let Some(zone) = ical::system_zone(&id) {
                z.known.insert(id, zone);
            }
        }
        let now = now_secs();
        let asked = month_asked();
        let (from, to) = span(now);
        let found = ical::occurrences(&comps, &z, &[], from, to).into_iter().map(|f| (f, None)).collect();
        publish(found, now);
        for _ in 0..60 {
            if month_asked() != asked && month_asked().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

// ---- EDS ----

/// Highest version available (Sources5, Calendar8).
struct Names {
    sources: String,
    calendars: String,
}

impl Names {
    fn find(conn: &Connection) -> Option<Names> {
        let bus = zbus::blocking::fdo::DBusProxy::new(conn).ok()?;
        let mut names: Vec<String> = bus.list_activatable_names().ok()?.into_iter().map(|n| n.to_string()).collect();
        names.extend(bus.list_names().ok()?.into_iter().map(|n| n.to_string()));
        let newest = |kind: &str| {
            let prefix = format!("{DATASERVER}{kind}");
            names.iter().filter_map(|n| n.strip_prefix(&prefix)?.parse::<u32>().ok()).max().map(|v| format!("{prefix}{v}"))
        };
        Some(Names { sources: newest("Sources")?, calendars: newest("Calendar")? })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Source {
    pub uid: String,
    pub parent: String,
    pub name: String,
    pub enabled: bool,
    /// Colour and `Selected`.
    pub calendar: Option<(Option<u32>, bool)>,
    /// `CalendarEnabled`.
    pub calendars_on: Option<bool>,
    /// To detect declined invitations.
    pub emails: Vec<String>,
}

pub fn source_of(uid: &str, data: &str) -> Source {
    let mut section = String::new();
    let mut s = Source { uid: uid.to_string(), enabled: true, ..Default::default() };
    let mut colour = None;
    let mut selected = true;
    let mut is_calendar = false;
    for line in data.lines().map(str::trim) {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.to_string();
            is_calendar |= section == "Calendar";
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        let yes = !value.eq_ignore_ascii_case("false");
        match (section.as_str(), key) {
            ("Data Source", "DisplayName") => s.name = value.to_string(),
            ("Data Source", "Parent") => s.parent = value.to_string(),
            ("Data Source", "Enabled") => s.enabled = yes,
            ("Calendar", "Color") => colour = colour_of(value),
            ("Calendar", "Selected") => selected = yes,
            ("Calendar", "Enabled") => s.enabled &= yes,
            ("Collection", "CalendarEnabled") => s.calendars_on = Some(yes),
            ("Authentication", "User") | ("Collection", "Identity") | ("Webdav Backend", "EmailAddress") | ("Mail Identity", "Address") if value.contains('@') => {
                let mail = value.to_lowercase();
                if !s.emails.contains(&mail) {
                    s.emails.push(mail);
                }
            }
            _ => {}
        }
    }
    s.calendar = is_calendar.then_some((colour, selected));
    s
}

/// Also takes GTK's 12-digit form.
fn colour_of(s: &str) -> Option<u32> {
    let hex = s.trim().strip_prefix('#')?;
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok(),
        12 => {
            let c = |i: usize| u32::from_str_radix(&hex[i..i + 2], 16).ok();
            Some(c(0)? << 16 | c(4)? << 8 | c(8)?)
        }
        _ => None,
    }
}

/// Each inherits its ancestors' email addresses.
pub fn shown(sources: &[Source]) -> Vec<Source> {
    let by_uid: HashMap<&str, &Source> = sources.iter().map(|s| (s.uid.as_str(), s)).collect();
    sources
        .iter()
        .filter(|s| s.calendar.is_some_and(|(_, selected)| selected) && s.enabled)
        .filter(|s| {
            let mut parent = by_uid.get(s.parent.as_str());
            for _ in 0..8 {
                let Some(p) = parent else { return true };
                if !p.enabled || p.calendars_on == Some(false) {
                    return false;
                }
                parent = by_uid.get(p.parent.as_str());
            }
            true
        })
        .map(|s| {
            let mut s = s.clone();
            let mut parent = by_uid.get(s.parent.as_str());
            for _ in 0..8 {
                let Some(p) = parent else { break };
                for e in &p.emails {
                    if !s.emails.contains(e) {
                        s.emails.push(e.clone());
                    }
                }
                parent = by_uid.get(p.parent.as_str());
            }
            s
        })
        .collect()
}

struct Open {
    source: Source,
    bus: String,
    path: OwnedObjectPath,
    view: Option<OwnedObjectPath>,
    /// Full series for recurring ones.
    objects: Vec<String>,
    me: Vec<String>,
    dirty: Option<Instant>,
}

enum Heard {
    View(String),
    Sources,
    Owner(String),
    Asked,
}

fn listen(conn: &Connection, rule: zbus::MatchRule<'static>, say: mpsc::Sender<Heard>, what: fn(&zbus::Message) -> Option<Heard>) {
    let conn = conn.clone();
    std::thread::Builder::new()
        .name("calendar-heard".into())
        .spawn(move || {
            let Ok(heard) = zbus::blocking::MessageIterator::for_match_rule(rule, &conn, Some(512)) else { return };
            for m in heard.flatten() {
                if let Some(h) = what(&m)
                    && say.send(h).is_err()
                {
                    return;
                }
            }
        })
        .ok();
}

fn rules() -> zbus::Result<[zbus::MatchRule<'static>; 3]> {
    use zbus::message::Type;
    Ok([
        zbus::MatchRule::builder().msg_type(Type::Signal).interface(VIEW)?.build(),
        zbus::MatchRule::builder().msg_type(Type::Signal).path_namespace(SOURCE_MANAGER)?.build(),
        zbus::MatchRule::builder().msg_type(Type::Signal).sender("org.freedesktop.DBus")?.interface("org.freedesktop.DBus")?.member("NameOwnerChanged")?.arg0ns("org.gnome.evolution.dataserver")?.build(),
    ])
}

fn follow_eds(conn: &Connection, names: &Names, zones: &mut HashMap<String, Zone>) {
    static HEARD: Mutex<Option<mpsc::Receiver<Heard>>> = Mutex::new(None);
    let Ok(mut heard) = HEARD.lock() else { return };
    if heard.is_none() {
        let (say, h) = mpsc::channel();
        let Ok([views, sources, owners]) = rules() else { return };
        listen(conn, views, say.clone(), |m| Some(Heard::View(m.header().path()?.to_string())));
        listen(conn, sources, say.clone(), |_| Some(Heard::Sources));
        // Only names that had an owner: a first start is our own activation.
        listen(conn, owners, say.clone(), |m| {
            let (name, old, _): (String, String, String) = m.body().deserialize().ok()?;
            (!old.is_empty()).then_some(Heard::Owner(name))
        });
        if let Ok(mut s) = SHARED.lock() {
            s.wake = Some(say);
        }
        *heard = Some(h);
    }
    let Some(heard) = heard.as_ref() else { return };
    let mut open: Vec<Open> = Vec::new();
    let Some(sources) = read_sources(conn, names) else { return };
    reopen(conn, names, &sources, &mut open);
    let mut read_all = Instant::now();
    let mut window = span(now_secs());
    let mut sources_again: Option<Instant> = None;
    let mut said_at = Instant::now() - SAY_AGAIN;
    let mut gone_at: Option<Instant> = None;
    let mut say_now = false;
    loop {
        let now = now_secs();
        if read_all.elapsed() >= AGAIN {
            read_all = Instant::now();
            window = span(now);
            for o in &mut open {
                o.dirty = Some(Instant::now());
            }
            if let Some(sources) = read_sources(conn, names) {
                reopen(conn, names, &sources, &mut open);
            }
        }
        let mut changed = false;
        for o in open.iter_mut().filter(|o| o.dirty.is_some_and(|d| d <= Instant::now())) {
            o.dirty = None;
            if let Some(objects) = read(conn, o, window) {
                changed |= o.objects != objects;
                o.objects = objects;
            }
        }
        if sources_again.is_some_and(|d| d <= Instant::now()) {
            sources_again = None;
            if let Some(sources) = read_sources(conn, names) {
                changed |= reopen(conn, names, &sources, &mut open);
            }
        }
        if changed || say_now || said_at.elapsed() >= SAY_AGAIN {
            said_at = Instant::now();
            say_now = false;
            let z = learn_zones(conn, &open, zones);
            let mut found = Vec::new();
            for o in &open {
                let comps: Vec<Comp> = o.objects.iter().flat_map(|t| ical::parse(t)).collect();
                let me: Vec<String> = o.me.iter().chain(&o.source.emails).cloned().collect();
                let colour = o.source.calendar.and_then(|(c, _)| c);
                found.extend(ical::occurrences(&comps, &z, &me, window.0, window.1).into_iter().map(|f| (f, colour)));
            }
            publish(found, now);
        }
        if let Some(at) = gone_at
            && at.elapsed() > Duration::from_secs(2)
        {
            close(conn, &mut open);
            return;
        }
        let mut next = said_at + SAY_AGAIN;
        next = next.min(read_all + AGAIN);
        for d in open.iter().filter_map(|o| o.dirty).chain(sources_again).chain(gone_at.map(|g| g + Duration::from_secs(2))) {
            next = next.min(d);
        }
        match heard.recv_timeout(next.saturating_duration_since(Instant::now()).max(Duration::from_millis(50))) {
            Ok(Heard::View(path)) => {
                for o in open.iter_mut().filter(|o| o.view.as_ref().is_some_and(|v| v.as_str() == path)) {
                    o.dirty.get_or_insert(Instant::now() + Duration::from_millis(400));
                }
            }
            Ok(Heard::Sources) => {
                sources_again.get_or_insert(Instant::now() + Duration::from_millis(600));
            }
            Ok(Heard::Owner(name)) => {
                if name == names.sources || name == names.calendars {
                    gone_at.get_or_insert(Instant::now());
                }
            }
            Ok(Heard::Asked) => {
                let wanted = span(now_secs());
                if wanted != window {
                    window = wanted;
                    for o in &mut open {
                        o.dirty = Some(Instant::now());
                    }
                }
                say_now = true;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                close(conn, &mut open);
                return;
            }
        }
    }
}

fn read_sources(conn: &Connection, names: &Names) -> Option<Vec<Source>> {
    type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;
    let reply = conn.call_method(Some(names.sources.as_str()), SOURCE_MANAGER, Some("org.freedesktop.DBus.ObjectManager"), "GetManagedObjects", &()).ok()?;
    let objects: Objects = reply.body().deserialize().ok()?;
    let mut sources: Vec<Source> = objects
        .values()
        .filter_map(|ifaces| {
            let props = ifaces.get(SOURCE)?;
            let uid: String = props.get("UID")?.downcast_ref::<String>().ok()?;
            let data: String = props.get("Data")?.downcast_ref::<String>().ok()?;
            Some(source_of(&uid, &data))
        })
        .collect();
    sources.sort_by(|a, b| a.uid.cmp(&b.uid));
    Some(sources)
}

/// Returns whether anything changed.
fn reopen(conn: &Connection, names: &Names, sources: &[Source], open: &mut Vec<Open>) -> bool {
    let wanted = shown(sources);
    let mut changed = false;
    let before = open.len();
    open.retain(|o| {
        let keep = wanted.iter().any(|w| w.uid == o.source.uid);
        if !keep {
            close_one(conn, o);
        }
        keep
    });
    changed |= open.len() != before;
    for w in wanted {
        if let Some(o) = open.iter_mut().find(|o| o.source.uid == w.uid) {
            changed |= o.source != w;
            o.source = w;
            continue;
        }
        if let Some(o) = open_one(conn, names, w) {
            open.push(o);
            changed = true;
        }
    }
    changed
}

fn open_one(conn: &Connection, names: &Names, source: Source) -> Option<Open> {
    let reply = conn.call_method(Some(names.calendars.as_str()), FACTORY, Some(CALENDAR_FACTORY), "OpenCalendar", &(source.uid.as_str(),)).ok()?;
    let (path, bus): (String, String) = reply.body().deserialize().ok()?;
    let path = OwnedObjectPath::try_from(path).ok()?;
    conn.call_method(Some(bus.as_str()), &path, Some(CALENDAR), "Open", &()).ok()?;
    let me: Vec<String> = conn
        .call_method(Some(bus.as_str()), &path, Some(PROPERTIES), "Get", &(CALENDAR, "CalEmailAddress"))
        .ok()
        .and_then(|r| r.body().deserialize::<OwnedValue>().ok())
        .and_then(|v| v.downcast_ref::<String>().ok())
        .filter(|m| m.contains('@'))
        .map(|m| vec![m.to_lowercase()])
        .unwrap_or_default();
    // Used only for change signals; contents are read separately.
    let view = conn
        .call_method(Some(bus.as_str()), &path, Some(CALENDAR), "GetView", &("#t",))
        .ok()
        .and_then(|r| r.body().deserialize::<OwnedObjectPath>().ok())
        .filter(|v| {
            let _ = conn.call_method(Some(bus.as_str()), v, Some(VIEW), "SetFlags", &(0u32,));
            conn.call_method(Some(bus.as_str()), v, Some(VIEW), "Start", &()).is_ok()
        });
    Some(Open { source, bus, path, view, objects: Vec::new(), me, dirty: Some(Instant::now()) })
}

fn close_one(conn: &Connection, o: &Open) {
    if let Some(v) = &o.view {
        let _ = conn.call_method(Some(o.bus.as_str()), v, Some(VIEW), "Dispose", &());
    }
    let _ = conn.call_method(Some(o.bus.as_str()), &o.path, Some(CALENDAR), "Close", &());
}

fn close(conn: &Connection, open: &mut Vec<Open>) {
    for o in open.drain(..) {
        close_one(conn, &o);
    }
}

fn utc_said(t: i64) -> String {
    let (y, m, d) = ical::civil_from_days(t.div_euclid(DAY));
    let s = t.rem_euclid(DAY);
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// Series are fetched whole: the range query misses instances moved out of range.
fn read(conn: &Connection, o: &Open, (from, to): (i64, i64)) -> Option<Vec<String>> {
    let query = format!("(occur-in-time-range? (make-time \"{}\") (make-time \"{}\"))", utc_said(from), utc_said(to));
    let reply = conn.call_method(Some(o.bus.as_str()), &o.path, Some(CALENDAR), "GetObjectList", &(query.as_str(),)).ok()?;
    let listed: Vec<String> = reply.body().deserialize().ok()?;
    let mut out = Vec::new();
    let mut series: Vec<String> = Vec::new();
    for text in listed {
        if text.contains("RRULE") || text.contains("RDATE") || text.contains("RECURRENCE-ID") {
            for e in ical::parse(&text).iter().flat_map(|c| c.events()) {
                let uid = e.text("UID");
                if !series.contains(&uid) {
                    series.push(uid);
                }
            }
        } else {
            out.push(text);
        }
    }
    for uid in series {
        match conn.call_method(Some(o.bus.as_str()), &o.path, Some(CALENDAR), "GetObject", &(uid.as_str(), "")).ok().and_then(|r| r.body().deserialize::<String>().ok()) {
            Some(all) => out.push(all),
            None => continue,
        }
    }
    out.sort();
    Some(out)
}

/// Calendar's `GetTimezone`, else system zoneinfo; cached in `known`.
fn learn_zones(conn: &Connection, open: &[Open], known: &mut HashMap<String, Zone>) -> Zones {
    let mut z = Zones { here: here(), known: std::mem::take(known) };
    for o in open {
        let comps: Vec<Comp> = o.objects.iter().flat_map(|t| ical::parse(t)).collect();
        z.learn(&comps);
        for id in z.unknown(&comps) {
            let given = conn
                .call_method(Some(o.bus.as_str()), &o.path, Some(CALENDAR), "GetTimezone", &(id.as_str(),))
                .ok()
                .and_then(|r| r.body().deserialize::<String>().ok())
                .and_then(|t| ical::parse(&t).into_iter().find(|c| c.kind == "VTIMEZONE"))
                .map(|tz| ical::zone_from_vtimezone(&tz))
                .filter(|zone| !zone.changes.is_empty() || zone.before != 0);
            match given.or_else(|| ical::system_zone(&id)) {
                Some(zone) => {
                    z.known.insert(id, zone);
                }
                None => {
                    let here = z.here.clone();
                    z.known.insert(id, here);
                }
            }
        }
    }
    *known = z.known.clone();
    z
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERSONAL: &str = "\n[Data Source]\nDisplayName=Personal\nEnabled=true\nParent=local-stub\n\n[Calendar]\nBackendName=local\nColor=#62a0ea\nSelected=true\n";
    const GOOGLE: &str = "[Data Source]\nDisplayName=ada@example.org\nEnabled=true\nParent=\n\n[Collection]\nBackendName=google\nCalendarEnabled=true\nIdentity=ada@example.org\n\n[Authentication]\nUser=Ada@Example.org\n";
    const WORK: &str = "[Data Source]\nDisplayName=Work\nDisplayName[de]=Arbeit\nEnabled=true\nParent=google-ada\n\n[Calendar]\nBackendName=caldav\nColor=#e66100\n";
    const HIDDEN: &str = "[Data Source]\nDisplayName=Hidden\nEnabled=true\nParent=google-ada\n\n[Calendar]\nBackendName=caldav\nSelected=false\n";
    const TASKS: &str = "[Data Source]\nDisplayName=Tasks\nEnabled=true\n\n[Task List]\nBackendName=local\n";

    #[test]
    fn sources_read() {
        let s = source_of("system-calendar", PERSONAL);
        assert_eq!((s.name.as_str(), s.parent.as_str(), s.enabled, s.calendar), ("Personal", "local-stub", true, Some((Some(0x62a0ea), true))));
        let g = source_of("google-ada", GOOGLE);
        assert_eq!((g.calendar, g.calendars_on, g.emails.clone()), (None, Some(true), vec!["ada@example.org".to_string()]));
        assert_eq!(source_of("work", WORK).name, "Work");
        assert_eq!(source_of("tasks", TASKS).calendar, None);
        assert_eq!(colour_of("#ffffbebe6f6f"), Some(0xffbe6f));
    }

    #[test]
    fn which_calendars_are_shown() {
        let all = |google: &str| vec![source_of("system-calendar", PERSONAL), source_of("google-ada", google), source_of("work", WORK), source_of("hidden", HIDDEN), source_of("tasks", TASKS)];
        let uids = |s: Vec<Source>| s.into_iter().map(|s| s.uid).collect::<Vec<_>>();
        assert_eq!(uids(shown(&all(GOOGLE))), vec!["system-calendar", "work"]);
        assert_eq!(uids(shown(&all(&GOOGLE.replace("CalendarEnabled=true", "CalendarEnabled=false")))), vec!["system-calendar"]);
        assert_eq!(uids(shown(&all(&GOOGLE.replace("Enabled=true\nParent", "Enabled=false\nParent")))), vec!["system-calendar"]);
        assert_eq!(shown(&all(GOOGLE))[1].emails, vec!["ada@example.org".to_string()]);
    }

    #[test]
    fn a_months_events() {
        let e = |starts: i64, ends: i64| Event { starts, ends, all_day: false, when: String::new(), day: String::new(), what: format!("{starts}"), colour: None, place: String::new(), link: None };
        let all = [e(0, 100), e(90, 300), e(200, 200), e(500, 600), e(1000, 1100)];
        let whats = |v: Vec<Event>| v.into_iter().map(|e| e.what).collect::<Vec<_>>();
        assert_eq!(whats(in_range(&all, 100, 600)), ["90", "200", "500"]);
    }

    #[test]
    fn queries_said_in_utc() {
        assert_eq!(utc_said(ical::days_from_civil(2026, 12, 9) * DAY + 14 * 3600 + 30 * 60 + 5), "20261209T143005Z");
    }

    /// `cargo test -- --ignored eds_now --nocapture`
    #[test]
    #[ignore]
    fn eds_now() {
        let _ = events();
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            if !events().is_empty() {
                break;
            }
        }
        for e in events() {
            println!("{e:?}");
        }
    }
}
