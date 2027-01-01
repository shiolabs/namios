//! Focus modes: Do Not Disturb and Sleep (plus warmer colours until morning); quiet hours act as DND.
//! Stored as `notifications: { quiet: true, quiet-until: "2026-11-08 19:00", focus: sleep }`.

use gpui::App;

use crate::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    DoNotDisturb,
    Sleep,
}

/// End time in Unix seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Focus {
    pub kind: Kind,
    pub until: Option<i64>,
    pub hours: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    On,
    Hour,
    Evening,
    Tomorrow,
    Sleep,
}

impl Choice {
    /// As `notifications.modes` has it.
    pub fn id(self) -> &'static str {
        match self {
            Choice::On => "on",
            Choice::Hour => "hour",
            Choice::Evening => "evening",
            Choice::Tomorrow => "tomorrow",
            Choice::Sleep => "sleep",
        }
    }

    /// Its row, for tests/vm-quick.sh to press.
    pub fn place(self) -> &'static str {
        match self {
            Choice::On => "focus-on",
            Choice::Hour => "focus-hour",
            Choice::Evening => "focus-evening",
            Choice::Tomorrow => "focus-tomorrow",
            Choice::Sleep => "focus-sleep",
        }
    }
}

/// One that can be picked: its name, until when it is, and whether it's on.
pub struct Offered {
    pub choice: Choice,
    pub name: &'static str,
    pub until: String,
    pub on: bool,
}

/// Those that can be picked at this time of day, with the one that's on.
pub fn offered(focus: Option<Focus>, now: i64, clock: &str) -> Vec<Offered> {
    let focus = focus.filter(|f| !f.hours);
    // Timed choices match within two minutes of the stored value.
    let near = |a: i64, choice: Choice| until_of(choice, now).is_some_and(|b| (a - b).abs() < 120);
    let ticked = focus.map(|f| match (f.kind, f.until) {
        (Kind::Sleep, _) => Choice::Sleep,
        (_, None) => Choice::On,
        (_, Some(at)) if near(at, Choice::Evening) => Choice::Evening,
        (_, Some(at)) if near(at, Choice::Tomorrow) => Choice::Tomorrow,
        _ => Choice::Hour,
    });
    let mut choices = vec![(Choice::On, "Do Not Disturb"), (Choice::Hour, "For 1 hour")];
    if evening_ahead(now) || ticked == Some(Choice::Evening) {
        choices.push((Choice::Evening, "Until this evening"));
    }
    choices.extend([(Choice::Tomorrow, "Until tomorrow morning"), (Choice::Sleep, "Sleep")]);
    choices.into_iter().map(|(choice, name)| {
        let on = ticked == Some(choice);
        let ends = if on { focus.and_then(|f| f.until) } else { until_of(choice, now) };
        let until = ends.map_or_else(|| "Until turned off".to_string(), |at| format!("Until {}", time_of(at, clock)));
        Offered { choice, name, until, on }
    }).collect()
}

/// For components: `notifications.modes`.
pub fn told(settings: &Settings) -> serde_json::Value {
    offered(current(settings), seconds_now(), &settings.bar.clock).into_iter().map(|o| serde_json::json!({ "id": o.choice.id(), "name": o.name, "until": o.until, "selected": o.on })).collect()
}

/// A component's press on one of them; the one that's on is turned off.
pub fn choose(id: &str, cx: &mut App) {
    let settings = cx.global::<crate::settings::Now>().0.read(cx).clone();
    if let Some(o) = offered(current(&settings), seconds_now(), &settings.bar.clock).into_iter().find(|o| o.choice.id() == id) {
        set((!o.on).then_some(o.choice), cx);
    }
}

/// Local hours.
const EVENING: i32 = 19;
const MORNING: i32 = 8;
const WAKE: i32 = 7;

pub fn seconds_now() -> i64 {
    unsafe { libc::time(std::ptr::null_mut()) }
}

fn at_hour(now: i64, days: i32, hour: i32) -> i64 {
    let mut tm = crate::system::local(now);
    tm.tm_mday += days;
    tm.tm_hour = hour;
    tm.tm_min = 0;
    tm.tm_sec = 0;
    tm.tm_isdst = -1;
    unsafe { libc::mktime(&mut tm) }
}

/// None for indefinitely.
pub fn until_of(choice: Choice, now: i64) -> Option<i64> {
    let hour = crate::system::local(now).tm_hour;
    // Before 5:00, "tomorrow morning" means this morning.
    let next_morning = |at: i32| at_hour(now, if hour < 5 { 0 } else { 1 }, at);
    match choice {
        Choice::On => None,
        Choice::Hour => Some(now + 3600),
        Choice::Evening => Some(at_hour(now, 0, EVENING)),
        Choice::Tomorrow => Some(next_morning(MORNING)),
        Choice::Sleep => Some(next_morning(WAKE)),
    }
}

/// Before 18:00.
pub fn evening_ahead(now: i64) -> bool {
    crate::system::local(now).tm_hour < EVENING - 1
}

pub fn write_time(at: i64) -> String {
    crate::system::strftime(c"%Y-%m-%d %H:%M", &crate::system::local(at))
}

/// A `T` separator is accepted too.
pub fn read_time(text: &str) -> Option<i64> {
    let (date, time) = text.trim().split_once([' ', 'T'])?;
    let mut d = date.split('-').map(|p| p.parse::<i32>().ok());
    let mut t = time.split(':').map(|p| p.parse::<i32>().ok());
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = d.next()?? - 1900;
    tm.tm_mon = d.next()?? - 1;
    tm.tm_mday = d.next()??;
    tm.tm_hour = t.next()??;
    tm.tm_min = t.next()??;
    tm.tm_isdst = -1;
    let at = unsafe { libc::mktime(&mut tm) };
    (at != -1).then_some(at)
}

/// A manual Focus wins over quiet hours.
pub fn of(s: &Settings, now: i64, minute: u32) -> Option<Focus> {
    if s.quiet && s.quiet_until.is_none_or(|until| now < until) {
        return Some(Focus { kind: if s.focus == "sleep" { Kind::Sleep } else { Kind::DoNotDisturb }, until: s.quiet_until, hours: false });
    }
    let (from, until) = s.quiet_hours?;
    if !crate::running::within(minute, from, until) {
        return None;
    }
    let ends = at_hour(now, 0, 0) + i64::from(until) * 60;
    Some(Focus { kind: Kind::DoNotDisturb, until: Some(if ends <= now { ends + 86400 } else { ends }), hours: true })
}

pub fn current(s: &Settings) -> Option<Focus> {
    of(s, seconds_now(), crate::running::minute_of_day())
}

/// Warms the screen regardless of the Night setting.
pub fn sleeping(s: &Settings) -> bool {
    current(s).is_some_and(|f| f.kind == Kind::Sleep)
}

pub fn ended(s: &Settings, now: i64) -> bool {
    s.quiet && s.quiet_until.is_some_and(|until| now >= until)
}

pub fn said(focus: &Focus, clock: &str) -> (String, Option<String>) {
    let name = match (focus.kind, focus.hours) {
        (Kind::Sleep, _) => "Sleep",
        (_, true) => "Scheduled",
        _ => "Do Not Disturb",
    };
    let until = focus.until.map(|at| format!("Until {}", time_of(at, clock)));
    (name.to_string(), until)
}

pub fn time_of(at: i64, clock: &str) -> String {
    let tm = crate::system::local(at);
    let time = crate::system::clock_of(&tm, clock, false);
    let now = seconds_now();
    if at < at_hour(now, 1, 0) {
        time
    } else if at < at_hour(now, 2, 0) {
        format!("{time} tomorrow")
    } else {
        format!("{time}, {}", crate::system::strftime(c"%A", &tm))
    }
}

/// None turns it off.
pub fn set(choice: Option<Choice>, cx: &mut App) {
    let now = seconds_now();
    let until = choice.and_then(|c| until_of(c, now));
    set_until(choice.is_some(), until, choice == Some(Choice::Sleep), cx);
}

/// Used by `nami desktop dnd`.
pub fn set_until(on: bool, until: Option<i64>, sleep: bool, cx: &mut App) {
    let (until, sleep) = if on { (until, sleep) } else { (None, false) };
    let choice = on.then_some(());
    let settings = cx.global::<crate::settings::Now>().0.clone();
    let had = settings.read(cx).clone();
    crate::settings::set(&["namios", "notifications", "quiet"], serde_json::json!(choice.is_some()));
    match until {
        Some(at) => crate::settings::set(&["namios", "notifications", "quiet-until"], serde_json::json!(write_time(at))),
        None if had.quiet_until.is_some() => crate::settings::unset(&["namios", "notifications", "quiet-until"]),
        None => {}
    }
    if sleep {
        crate::settings::set(&["namios", "notifications", "focus"], serde_json::json!("sleep"));
    } else if !had.focus.is_empty() {
        crate::settings::unset(&["namios", "notifications", "focus"]);
    }
    settings.update(cx, |s, cx| {
        s.quiet = choice.is_some();
        // Round to the minute, as stored in the file.
        s.quiet_until = until.and_then(|at| read_time(&write_time(at)));
        s.focus = if sleep { "sleep".into() } else { String::new() };
        crate::running::follow(s);
        cx.notify();
    });
    follow(cx);
}

pub fn toggle(cx: &mut App) {
    let on = cx.global::<crate::notifications::Shared>().0.read(cx).focus.is_some_and(|f| !f.hours);
    set((!on).then_some(Choice::On), cx);
}

pub fn follow(cx: &mut App) {
    let focus = current(cx.global::<crate::settings::Now>().0.read(cx));
    let notes = cx.global::<crate::notifications::Shared>().0.clone();
    let changed = notes.update(cx, |n, cx| {
        let was = n.focus;
        if n.focus != focus {
            n.focus = focus;
            n.quiet = focus.is_some();
            cx.notify();
        }
        // A change of kind, not of end time.
        (was.map(|f| f.kind) != focus.map(|f| f.kind)).then_some((focus.is_some(), focus.or(was).is_some_and(|f| f.kind == Kind::Sleep)))
    });
    if let Some((on, sleep)) = changed {
        crate::island::focus(on, sleep, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(at: i64) -> (i32, i32, i32) {
        let tm = crate::system::local(at);
        (tm.tm_yday, tm.tm_hour, tm.tm_min)
    }

    #[test]
    fn times_written_and_read() {
        let at = read_time("2026-11-08 19:00").unwrap();
        assert_eq!(write_time(at), "2026-11-08 19:00");
        assert_eq!(read_time("2026-11-08T07:30"), read_time("2026-11-08 07:30"));
        assert_eq!(read_time("soon"), None);
        assert_eq!(read_time("2026-11-08"), None);
    }

    #[test]
    fn how_long_each_lasts() {
        let now = read_time("2026-11-08 14:20").unwrap();
        let day = local(now).0;
        assert_eq!(until_of(Choice::On, now), None);
        assert_eq!(until_of(Choice::Hour, now), Some(now + 3600));
        assert_eq!(local(until_of(Choice::Evening, now).unwrap()), (day, 19, 0));
        assert_eq!(local(until_of(Choice::Tomorrow, now).unwrap()), (day + 1, 8, 0));
        assert_eq!(local(until_of(Choice::Sleep, now).unwrap()), (day + 1, 7, 0));
        assert!(evening_ahead(now));
        let early = read_time("2026-11-08 02:00").unwrap();
        assert_eq!(local(until_of(Choice::Tomorrow, early).unwrap()), (day, 8, 0));
        assert_eq!(local(until_of(Choice::Sleep, early).unwrap()), (day, 7, 0));
        assert!(!evening_ahead(read_time("2026-11-08 18:30").unwrap()));
    }
}
