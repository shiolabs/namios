//! Background event sources for the island: Bluetooth connections (BlueZ, UPower battery),
//! upcoming Calendar events (eds), first-boot setup progress (/run/nami-seed/status).

use std::time::{Duration, SystemTime};

use gpui::{App, Entity};

use super::Island;

pub fn start(island: Entity<Island>, cx: &mut App) {
    let (said, mut heard) = futures::channel::mpsc::unbounded::<Connected>();
    std::thread::spawn(move || follow_bluetooth(said));
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some((path, name, icon, battery)) = heard.next().await {
            let _ = cx.update(|cx| super::bluetooth(&path, name, icon, battery, cx));
        }
    })
    .detach();

    cx.spawn(async move |cx| follow_seed(cx).await).detach();

    // Rechecked every 30 s: "about to start" depends on the clock.
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        let mut heard = crate::eds::follow();
        let mut events: Vec<crate::widget_data::Event> = Vec::new();
        let mut swept = std::time::Instant::now();
        loop {
            while let Ok(now) = heard.try_recv() {
                events = now.into_iter().take(8).collect();
            }
            let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let soon = super::soon_of(&events, now);
            let ok = island.update(cx, |i, cx| {
                if i.events != events || i.soon != soon {
                    i.events.clone_from(&events);
                    i.soon = soon;
                    cx.notify();
                }
            });
            let _ = ok;
            if swept.elapsed() > Duration::from_secs(3600) {
                swept = std::time::Instant::now();
                cx.background_executor().spawn(async { super::shelf::sweep() }).await;
            }
            let wait = if island.read_with(cx, |i, _| i.soon.is_some()) { 60 - now.rem_euclid(60) as u64 } else { 30 };
            let timer = cx.background_executor().timer(Duration::from_secs(wait.max(1)));
            if let futures::future::Either::Right((Some(now), _)) = futures::future::select(Box::pin(timer), heard.next()).await {
                events = now.into_iter().take(8).collect();
            }
        }
    })
    .detach();
}

/// Notifies on end only if it ended this session or within 5 min before; then runs `after_seed`.
async fn follow_seed(cx: &mut gpui::AsyncApp) {
    let file = std::path::Path::new("/run/nami-seed/status");
    let mut seen: Option<SystemTime> = None;
    let mut going = false;
    let started = SystemTime::now();
    loop {
        let changed = std::fs::metadata(file).and_then(|m| m.modified()).ok();
        if changed.is_some() && changed != seen {
            seen = changed;
            let said = std::fs::read_to_string(file).unwrap_or_default();
            let get = |k: &str| said.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('='))).unwrap_or("").to_string();
            let (state, detail) = (get("state"), get("detail"));
            let now = Some(super::Seeding { state: state.clone(), percent: get("percent").parse().unwrap_or(0), detail: detail.clone() });
            let fresh = going || changed.is_some_and(|c| started.duration_since(c).map_or(true, |d| d < Duration::from_secs(300)));
            match state.as_str() {
                "working" | "waiting" => {
                    going = true;
                    let _ = cx.update(|cx| super::seeding(now, None, cx));
                }
                "failed" => {
                    let _ = cx.update(|cx| {
                        super::seeding(now, fresh.then_some(false), cx);
                        if fresh {
                            crate::notifications::post("namiOS", "Setup Incomplete".into(), "Some of your apps couldn't be added. Click Setup Incomplete in the menu bar to try again.".into(), None, cx);
                        }
                    });
                    going = false;
                }
                "done" => {
                    let _ = cx.update(|cx| {
                        super::seeding(None, fresh.then_some(true), cx);
                        if fresh {
                            crate::notifications::post("namiOS", "Your Computer Is Ready".into(), "Your apps and settings are installed.".into(), None, cx);
                        }
                    });
                    if fresh {
                        std::thread::spawn(move || after_seed(detail == "user"));
                    }
                    going = false;
                }
                _ => {}
            }
        } else if changed.is_none() && going {
            going = false;
            let _ = cx.update(|cx| super::seeding(None, None, cx));
        }
        cx.background_executor().timer(Duration::from_secs(if going { 2 } else { 10 })).await;
    }
}

/// With `fresh` (user file from a config repo), moves ~/.config/nami aside and reruns
/// nami-first-login.service; else re-applies the user's file if that service failed.
fn after_seed(fresh: bool) {
    use std::process::Command;
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let me = std::env::var("USER").unwrap_or_default();
    let theirs = std::fs::read_to_string(crate::nami::existing(format!("/etc/nami/{me}/user.nami.yaml").into())).ok();
    let file = crate::nami::user_file();
    let mine = std::fs::read_to_string(&file).ok();
    let copy = home.join(".config/nami");
    if fresh && theirs.is_some() && theirs != mine && !copy.join(".git").exists() {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if copy.exists() && std::fs::rename(&copy, home.join(format!(".config/nami.before-setup-{stamp}"))).is_err() {
            return;
        }
        let _ = std::fs::remove_file(home.join("user.nami"));
        let _ = Command::new("systemctl").args(["--user", "start", "--no-block", "nami-first-login.service"]).status();
        return;
    }
    let failed = Command::new("systemctl").args(["--user", "is-failed", "--quiet", "nami-first-login.service"]).status().is_ok_and(|s| s.success());
    if failed && file.exists() {
        let _ = Command::new("/nami/bin/nami").arg("apply").arg(&file).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    }
}

/// Device path if a `gdbus monitor` line reports `'Connected': <true>`.
pub fn connected(line: &str) -> Option<&str> {
    let (path, rest) = line.split_once(": ")?;
    (path.starts_with("/org/bluez/") && rest.contains("'org.bluez.Device1'") && rest.contains("'Connected': <true>")).then_some(path.trim())
}

/// Parses `busctl get-property` output: `s "AirPods Pro"` or `y 76`.
pub fn said_string(said: &str) -> Option<String> {
    let rest = said.trim().strip_prefix("s ")?;
    Some(rest.trim().trim_matches('"').replace("\\\"", "\"")).filter(|s| !s.is_empty())
}

pub fn said_byte(said: &str) -> Option<u32> {
    said.trim().strip_prefix("y ")?.trim().parse().ok()
}

pub fn icon_of(kind: &str) -> &'static str {
    match kind {
        k if k.starts_with("audio-head") || k == "audio-card" => "headphones",
        "audio-speakers" => "volume",
        "input-mouse" | "input-tablet" => "mouse",
        "input-keyboard" => "keyboard",
        "input-gaming" => "gamepad",
        "phone" => "phone",
        _ => "bluetooth",
    }
}

pub fn battery_in(dump: &str, path: &str) -> Option<u32> {
    let block = dump.split("\n\n").find(|b| b.lines().any(|l| l.trim().strip_prefix("native-path:").is_some_and(|p| p.trim() == path)))?;
    block.lines().find_map(|l| l.trim().strip_prefix("percentage:")).and_then(|p| p.trim().trim_end_matches('%').split(['.', ',']).next()?.parse().ok())
}

/// BlueZ path, name, icon, battery percentage.
type Connected = (String, String, &'static str, Option<u32>);

fn follow_bluetooth(said: futures::channel::mpsc::UnboundedSender<Connected>) {
    use std::io::BufRead;
    loop {
        let mut command = std::process::Command::new("gdbus");
        command.args(["monitor", "--system", "--dest", "org.bluez"]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let Ok(mut child) = command.spawn() else {
            std::thread::sleep(Duration::from_secs(600));
            continue;
        };
        if let Some(out) = child.stdout.take() {
            for line in std::io::BufReader::new(out).lines() {
                let Ok(line) = line else { break };
                let Some(path) = connected(&line).map(str::to_string) else { continue };
                let said = said.clone();
                // The battery level is published a moment after connecting.
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(1500));
                    let get = |interface: &str, property: &str| crate::bounded::text("busctl", &["--system", "get-property", "org.bluez", &path, interface, property], Duration::from_secs(3));
                    let name = said_string(&get("org.bluez.Device1", "Alias")).unwrap_or_else(|| "A Bluetooth device".into());
                    let icon = icon_of(&said_string(&get("org.bluez.Device1", "Icon")).unwrap_or_default());
                    let battery = battery_in(&crate::bounded::text("upower", &["--dump"], Duration::from_secs(3)), &path).or_else(|| said_byte(&get("org.bluez.Battery1", "Percentage")));
                    let _ = said.unbounded_send((path, name, icon, battery));
                });
            }
        }
        let _ = child.wait();
        if said.is_closed() {
            return;
        }
        std::thread::sleep(Duration::from_secs(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bluez_and_upower_as_they_say_it() {
        let line = "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF: org.freedesktop.DBus.Properties.PropertiesChanged ('org.bluez.Device1', {'Connected': <true>}, @as [])";
        assert_eq!(connected(line), Some("/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF"));
        assert_eq!(connected(&line.replace("<true>", "<false>")), None);
        assert_eq!(connected("/org/bluez/hci0: org.freedesktop.DBus.Properties.PropertiesChanged ('org.bluez.Adapter1', {'Discovering': <true>}, @as [])"), None);
        assert_eq!(said_string("s \"AirPods Pro\"\n").as_deref(), Some("AirPods Pro"));
        assert_eq!(said_byte("y 76\n"), Some(76));
        assert_eq!(icon_of("audio-headset"), "headphones");
        let dump = "Device: /org/freedesktop/UPower/devices/headset_dev_AA\n  native-path:          /org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF\n  model:                AirPods\n  percentage:          80%\n\nDevice: /org/freedesktop/UPower/devices/mouse\n  native-path:          /org/bluez/hci0/dev_11\n  percentage:          20%\n";
        assert_eq!(battery_in(dump, "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_FF"), Some(80));
        assert_eq!(battery_in(dump, "/org/bluez/hci0/dev_99"), None);
    }
}
