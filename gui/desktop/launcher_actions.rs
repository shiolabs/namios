//! Actions for the selected launcher row: Enter's action and the Actions menu (Ctrl+K).
//! Built from `Facts` so it's testable without a window.

use super::{Cmd, Row, Toggle};
use crate::store::Going;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub name: String,
    pub running: bool,
    pub pinned: bool,
    pub favourite: bool,
    /// As written in the user's file; enables Remove.
    pub package: Option<String>,
    pub on: Option<bool>,
    pub folder: bool,
    pub going: Option<Going>,
    pub offline: bool,
    pub sources: Vec<(String, &'static str)>,
    pub runs_once: bool,
    pub typed: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Does {
    Main,
    /// Ctrl+Enter: new window, Show in Files, toggle a switch, or run once.
    Other,
    Copy,
    CopyText(String),
    Dock(bool),
    Favourite(bool),
    ShowInApps,
    Quit,
    /// Settings asks first.
    Remove(String),
    OpenWith,
    OpenWithApp(String),
    Trash,
    CloseWindow,
    InstallFrom(String),
}

/// `apart` puts a separator before it.
#[derive(Clone, Debug, PartialEq)]
pub struct Act {
    pub label: String,
    pub keys: Option<&'static str>,
    pub does: Does,
    pub danger: bool,
    pub apart: bool,
}

fn act(label: impl Into<String>, keys: Option<&'static str>, does: Does) -> Act {
    Act { label: label.into(), keys, does, danger: false, apart: false }
}

impl Act {
    fn apart(mut self) -> Act {
        self.apart = true;
        self
    }
}

/// `None` when Enter does nothing (installing, offline).
pub fn enter_said(row: &Row, f: &Facts) -> Option<String> {
    Some(match row {
        Row::App(_) if f.running => format!("Go to {}", f.name),
        Row::App(_) => "Open App".into(),
        Row::Tile(_) if f.running => format!("Go to {}", f.name),
        Row::Tile(_) => format!("Open {}", f.name),
        Row::Window(_) => "Go to Window".into(),
        Row::File(_) if f.folder => "Open Folder".into(),
        Row::File(_) => "Open File".into(),
        Row::Sum(value, _) => format!("Copy {value}"),
        Row::Timer(_) => "Start Timer".into(),
        Row::Suggestion(_) | Row::Web(..) => "Search the Web".into(),
        Row::Component(r) if r.row.id.is_none() => return None,
        Row::Component(_) => "Select".into(),
        Row::Page(..) | Row::Setting(_) => "Open in Settings".into(),
        Row::Action(..) | Row::Toggle(_) | Row::Command(_) => f.name.clone(),
        Row::More(..) => "Show in Apps".into(),
        Row::Package(_) => match &f.going {
            Some(Going::Done) => format!("Open {}", f.name),
            Some(Going::Waiting | Going::Installing) => return None,
            _ if f.offline => return None,
            Some(Going::Failed(_)) => "Try Again".into(),
            None => format!("Install {}", f.name),
        },
        Row::Heading(_) => return None,
    })
}

/// The first is Enter's.
pub fn actions_of(row: &Row, f: &Facts) -> Vec<Act> {
    let enter = Some("Enter");
    match row {
        Row::App(_) | Row::Tile(_) => {
            let mut out = vec![act(if f.running { format!("Go to {}", f.name) } else { "Open".into() }, enter, Does::Main)];
            if f.running {
                out.push(act("New Window", Some("Ctrl Enter"), Does::Other));
            }
            out.push(act(if f.pinned { "Remove from Dock" } else { "Keep in Dock" }, Some("Ctrl D"), Does::Dock(!f.pinned)));
            out.push(act(if f.favourite { "Remove from Favourites" } else { "Add to Favourites" }, Some("Ctrl F"), Does::Favourite(!f.favourite)));
            out.push(act("Show in Apps", Some("Ctrl I"), Does::ShowInApps).apart());
            if f.running {
                out.push(act("Quit", Some("Ctrl Q"), Does::Quit));
            }
            if let Some(package) = &f.package {
                out.push(Act { danger: true, ..act(format!("Remove {}…", f.name), None, Does::Remove(package.clone())) });
            }
            out
        }
        Row::File(_) => vec![
            act("Open", enter, Does::Main),
            act("Show in Files", Some("Ctrl Enter"), Does::Other),
            act("Copy Path", Some("Ctrl C"), Does::Copy),
            act("Open With…", None, Does::OpenWith),
            act("Move to Trash", None, Does::Trash).apart(),
        ],
        Row::Window(_) => vec![act("Go to Window", enter, Does::Main), act("Close Window", None, Does::CloseWindow).apart()],
        Row::Sum(..) => vec![act("Copy", enter, Does::Main), act("Copy Expression", None, Does::CopyText(f.typed.clone()))],
        Row::Timer(_) => vec![act("Start Timer", enter, Does::Main)],
        Row::Suggestion(_) | Row::Web(..) => vec![act("Open in Browser", enter, Does::Main), act("Copy", Some("Ctrl C"), Does::Copy)],
        Row::Component(r) => {
            let mut out = vec![act("Copy", Some("Ctrl C"), Does::Copy)];
            if r.row.id.is_some() {
                out.insert(0, act("Select", enter, Does::Main));
            }
            out
        }
        Row::Page(..) => vec![act("Open in Settings", enter, Does::Main)],
        Row::Setting(_) => {
            let mut out = vec![act("Open in Settings", enter, Does::Main)];
            if let Some(on) = f.on {
                out.push(act(if on { "Turn Off" } else { "Turn On" }, Some("Ctrl Enter"), Does::Other));
            }
            out
        }
        Row::Action(..) | Row::Toggle(_) | Row::Command(_) => vec![act(f.name.clone(), enter, Does::Main)],
        Row::More(..) => vec![act("Show in Apps", enter, Does::Main)],
        Row::Package(_) => {
            let mut out: Vec<Act> = enter_said(row, f).map(|said| act(said, enter, Does::Main)).into_iter().collect();
            let busy = matches!(f.going, Some(Going::Waiting | Going::Installing | Going::Done)) || f.offline;
            if !busy {
                out.extend(f.sources.iter().map(|(address, name)| act(format!("Install from {name}"), None, Does::InstallFrom(address.clone()))));
                if f.runs_once {
                    out.push(act("Run Once in Terminal", Some("Ctrl Enter"), Does::Other));
                }
            }
            out.push(act("Show in Apps", Some("Ctrl I"), Does::ShowInApps).apart());
            out
        }
        Row::Heading(_) => Vec::new(),
    }
}

pub fn filtered(all: Vec<Act>, typed: &str) -> Vec<Act> {
    let words: Vec<String> = typed.to_lowercase().split_whitespace().map(String::from).collect();
    all.into_iter().filter(|a| words.iter().all(|w| a.label.to_lowercase().contains(w.as_str()))).collect()
}

/// Compared case-insensitively.
pub fn favourites_with(list: &[String], id: &str, add: bool) -> Vec<String> {
    let mut out: Vec<String> = list.iter().filter(|f| !f.eq_ignore_ascii_case(id)).cloned().collect();
    if add {
        out.push(id.to_string());
    }
    out
}

pub fn command_said(cmd: Cmd) -> (&'static str, &'static str, &'static str) {
    match cmd {
        Cmd::Clipboard => ("Clipboard History", "Text and images you copied", "clipboard"),
        Cmd::Layout => ("Window Layout", "Scrolling, Tiling or Floating", "windows-tiling"),
        Cmd::Screenshot => ("Take Screenshot", "Part of the screen", "area"),
    }
}

pub fn is_bound_to(row: &Row, action: &str) -> bool {
    let spawns = |word: &str| action.starts_with("Spawn(") && action.contains(word);
    let name = action.split(['(', '{', ' ']).next().unwrap_or_default();
    match row {
        Row::Command(Cmd::Clipboard) => spawns("\"clipboard\""),
        Row::Command(Cmd::Layout) => spawns("\"/etc/namios/windows\", \"toggle\""),
        Row::Command(Cmd::Screenshot) => name == "Screenshot",
        Row::Toggle(Toggle::Quiet) => spawns("\"focus\""),
        Row::Action(_, _, 0) => spawns("\"lock\""),
        _ => false,
    }
}

/// UTC ISO 8601 as in GTK's recently-used list, fractional seconds allowed.
pub fn seconds_of(iso: &str) -> Option<i64> {
    let (date, time) = iso.trim().trim_end_matches('Z').split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.split(':');
    let (h, min) = (t.next()?.parse::<i64>().ok()?, t.next()?.parse::<i64>().ok()?);
    let s = t.next().and_then(|s| s.split('.').next()?.parse::<i64>().ok()).unwrap_or(0);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + min * 60 + s)
}

pub fn ago(now: i64, then: i64) -> String {
    let s = (now - then).max(0);
    match s {
        0..60 => "Just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} h ago", s / 3600),
        86400..172800 => "Yesterday".into(),
        _ => format!("{} days ago", s / 86400),
    }
}

/// By Flathub id, or by the name in its store folder (`<hash>-krita-5.2.1`).
pub fn package_of(entry_id: &str, flatpak: bool, store_folder: Option<&str>, packages: &[String]) -> Option<String> {
    if flatpak {
        return packages.iter().find(|p| p.strip_prefix("flathub:").is_some_and(|id| id.eq_ignore_ascii_case(entry_id))).cloned();
    }
    let folder = store_folder?;
    // The version starts at the first part beginning with a digit.
    let rest = folder.split_once('-')?.1;
    let mut name = Vec::new();
    for part in rest.split('-') {
        if part.starts_with(|c: char| c.is_ascii_digit()) {
            break;
        }
        name.push(part);
    }
    let name = name.join("-");
    if name.is_empty() {
        return None;
    }
    packages
        .iter()
        .find(|p| {
            let bare = p.strip_prefix("nixpkgs:").unwrap_or(p);
            !bare.contains(':') && bare.rsplit('.').next().is_some_and(|b| b.eq_ignore_ascii_case(&name))
        })
        .cloned()
}

pub fn app_page(package: &str) -> String {
    format!("app:{}", package.strip_prefix("nixpkgs:").unwrap_or(package))
}
