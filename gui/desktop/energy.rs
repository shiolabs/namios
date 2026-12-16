//! Apps using significant energy, for the battery menu. Linux reports power only system-wide,
//! so CPU time of each app's process tree is the proxy. Runs only with a battery.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// `WEIGHT`: each sample's share of the moving average.
const EVERY: Duration = Duration::from_secs(5);
const WEIGHT: f32 = 0.25;
/// Percent of one core, sustained.
const A_LOT: f32 = 20.;

/// Percent of one core.
static BUSY: Mutex<Vec<(String, f32)>> = Mutex::new(Vec::new());

pub fn hungry() -> Vec<String> {
    let busy = BUSY.lock().map(|b| b.clone()).unwrap_or_default();
    let mut list: Vec<(String, f32)> = busy.into_iter().filter(|(_, p)| *p >= A_LOT).collect();
    list.sort_by(|a, b| b.1.total_cmp(&a.1));
    list.into_iter().map(|(app, _)| app).collect()
}

/// pid -> (parent pid, utime + stime in clock ticks).
fn processes() -> HashMap<i32, (i32, u64)> {
    let me = unsafe { libc::getuid() };
    let mut all = HashMap::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse::<i32>().ok()) else { continue };
        if entry.metadata().map(|m| std::os::unix::fs::MetadataExt::uid(&m)) .ok() != Some(me) {
            continue;
        }
        let Ok(stat) = std::fs::read_to_string(entry.path().join("stat")) else { continue };
        let Some(close) = stat.rfind(')') else { continue };
        let f: Vec<&str> = stat[close + 1..].split_whitespace().collect();
        let number = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        all.insert(pid, (number(1) as i32, number(11) + number(12)));
    }
    all
}

/// Up to 32 ancestors.
fn app_of(pid: i32, all: &HashMap<i32, (i32, u64)>, windows: &HashMap<i32, String>) -> Option<String> {
    let mut at = pid;
    for _ in 0..32 {
        if let Some(app) = windows.get(&at) {
            return Some(app.clone());
        }
        at = all.get(&at)?.0;
    }
    None
}

pub fn start() {
    std::thread::spawn(|| {
        let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f32;
        let mut before: Option<(Instant, HashMap<i32, (i32, u64)>)> = None;
        // Charge history and per-app CPU seconds on battery, for Settings > Battery.
        let mut written = None;
        let mut on_battery: HashMap<String, f32> = HashMap::new();
        let mut added_at = Instant::now();
        let mut apps = crate::apps::Apps::default();
        loop {
            std::thread::sleep(EVERY);
            crate::battery::record(&mut written);
            if added_at.elapsed() >= Duration::from_secs(300) {
                added_at = Instant::now();
                if !on_battery.is_empty() {
                    let used: Vec<(String, f32)> = on_battery.drain().map(|(id, s)| (apps.find(&id).map_or(id, |a| a.name.clone()), s)).collect();
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
                    crate::battery::add_app_use(&used, now);
                }
            }
            if crate::battery::own().is_none() {
                before = None;
                if let Ok(mut busy) = BUSY.lock() {
                    busy.clear();
                }
                continue;
            }
            let windows: HashMap<i32, String> = crate::niri::window_pids().into_iter().collect();
            let now = processes();
            let at = Instant::now();
            if let Some((then, was)) = &before {
                let seconds = at.duration_since(*then).as_secs_f32().max(0.5);
                let mut used: HashMap<String, f32> = HashMap::new();
                let unplugged = crate::battery::on_battery();
                for (pid, (_, time)) in &now {
                    let Some(app) = app_of(*pid, &now, &windows) else { continue };
                    let had = was.get(pid).map_or(*time, |w| w.1.min(*time));
                    if unplugged && *time > had {
                        *on_battery.entry(app.clone()).or_default() += (time - had) as f32 / ticks;
                    }
                    *used.entry(app).or_default() += (time - had) as f32 * 100. / ticks / seconds;
                }
                if let Ok(mut busy) = BUSY.lock() {
                    let open: std::collections::HashSet<&String> = windows.values().collect();
                    busy.retain(|(app, _)| open.contains(app));
                    for app in open {
                        let percent = used.get(app).copied().unwrap_or(0.);
                        match busy.iter_mut().find(|(a, _)| a == app) {
                            Some((_, p)) => *p = *p * (1. - WEIGHT) + percent * WEIGHT,
                            None => busy.push((app.clone(), percent)),
                        }
                    }
                }
            }
            before = Some((at, now));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::app_of;
    use std::collections::HashMap;

    #[test]
    fn a_process_is_its_windows_app() {
        let all: HashMap<i32, (i32, u64)> = [(10, (1, 0)), (11, (10, 0)), (12, (11, 0)), (20, (1, 0))].into_iter().collect();
        let windows: HashMap<i32, String> = [(10, "firefox".to_string())].into_iter().collect();
        assert_eq!(app_of(12, &all, &windows).as_deref(), Some("firefox"));
        assert_eq!(app_of(20, &all, &windows), None);
    }
}
