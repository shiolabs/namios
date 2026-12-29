//! What the Share shortcut shares: the text selected in any app (the primary selection), or
//! what's on the clipboard. Text and pictures become files in $XDG_RUNTIME_DIR, gone with the sheet.

use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(2);
const TEXT_NAME: &str = "Shared Text.txt";
/// On whatever a password manager puts there.
const SECRET: &str = "x-kde-passwordManagerHint";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum From {
    Selection,
    Clipboard,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub from: From,
    pub files: Vec<PathBuf>,
    /// The text's first words, shown for it to be recognised.
    pub words: Option<String>,
    /// What text can go to besides apps.
    pub actions: Vec<crate::share_actions::Action>,
    /// Files of ours: an app gets a copy that stays.
    pub made: bool,
}

#[derive(Debug, PartialEq)]
enum Kind<'a> {
    Files(&'a str),
    Text(&'a str),
    Picture(&'a str, &'static str),
}

/// What to ask for, of the types there are. Files first; plain text before a picture (a
/// spreadsheet's cells come as both).
fn kind(types: &str) -> Option<Kind<'_>> {
    let types: Vec<&str> = types.lines().map(str::trim).collect();
    if types.contains(&SECRET) {
        return None;
    }
    let has = |wanted: &[&str]| wanted.iter().find_map(|w| types.iter().find(|t| t.eq_ignore_ascii_case(w)).copied());
    if let Some(t) = has(&["x-special/gnome-copied-files", "text/uri-list"]) {
        return Some(Kind::Files(t));
    }
    if let Some(t) = has(&["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"]) {
        return Some(Kind::Text(t));
    }
    [("image/png", "png"), ("image/jpeg", "jpg"), ("image/webp", "webp"), ("image/gif", "gif"), ("image/tiff", "tiff"), ("image/bmp", "bmp")]
        .into_iter()
        .find_map(|(mime, ending)| Some(Kind::Picture(has(&[mime])?, ending)))
}

/// The first line with something in it, cut.
pub fn first_words(text: &str) -> Option<String> {
    const MOST: usize = 60;
    let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut cut: String = line.chars().take(MOST).collect();
    if cut.len() < line.len() {
        cut = format!("{}\u{2026}", cut.trim_end());
    }
    Some(cut)
}

pub fn dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("nami-share")
}

/// Only for the person: what's selected can be private.
fn write(dir: &Path, name: &str, bytes: &[u8]) -> Option<PathBuf> {
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).ok()?;
    let file = dir.join(name);
    std::fs::write(&file, bytes).ok()?;
    Some(file)
}

fn paste(from: From, args: &[&str]) -> Option<Vec<u8>> {
    let mut command = Command::new("wl-paste");
    if from == From::Selection {
        command.arg("--primary");
    }
    let out = crate::bounded::output(command.args(args), LIMIT)?;
    out.status.success().then_some(out.stdout)
}

fn source(from: From, dir: &Path) -> Option<Source> {
    let types = String::from_utf8(paste(from, &["--list-types"])?).ok()?;
    let ask = |kind: &str| paste(from, &["--no-newline", "--type", kind]);
    match kind(&types)? {
        Kind::Files(t) => {
            let (_, mut files) = crate::desk_layout::copied_files(&String::from_utf8_lossy(&ask(t)?));
            files.retain(|f| f.exists());
            (!files.is_empty()).then_some(Source { from, files, words: None, actions: Vec::new(), made: false })
        }
        Kind::Text(t) => {
            let bytes = ask(t)?;
            let text = String::from_utf8_lossy(&bytes);
            let words = first_words(&text)?;
            let actions = crate::share_actions::for_text(&text);
            Some(Source { from, files: vec![write(dir, TEXT_NAME, &bytes)?], words: Some(words), actions, made: true })
        }
        Kind::Picture(t, ending) => {
            let bytes = ask(t)?;
            (!bytes.is_empty()).then_some(())?;
            Some(Source { from, files: vec![write(dir, &format!("Shared Picture.{ending}"), &bytes)?], words: None, actions: Vec::new(), made: true })
        }
    }
}

/// The selection first, then the clipboard unless it's the same text. Runs `wl-paste`, so not
/// on the main thread.
pub fn gather() -> Vec<Source> {
    let dir = dir();
    clear();
    let mut found: Vec<Source> = Vec::new();
    for (from, folder) in [(From::Selection, "selection"), (From::Clipboard, "clipboard")] {
        let Some(s) = source(from, &dir.join(folder)) else { continue };
        let same = |a: &Source| a.made && s.made && a.files.len() == 1 && s.files.len() == 1 && std::fs::read(&a.files[0]).ok() == std::fs::read(&s.files[0]).ok();
        if !found.iter().any(same) {
            found.push(s);
        }
    }
    found
}

pub fn clear() {
    let _ = std::fs::remove_dir_all(dir());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_asked_for() {
        assert_eq!(kind("text/plain\nUTF8_STRING\ntext/plain;charset=utf-8\n"), Some(Kind::Text("text/plain;charset=utf-8")));
        assert_eq!(kind("text/html\nimage/png\n"), Some(Kind::Picture("image/png", "png")));
        // A spreadsheet's cells.
        assert_eq!(kind("image/png\ntext/plain\n"), Some(Kind::Text("text/plain")));
        assert_eq!(kind("text/plain\ntext/uri-list\n"), Some(Kind::Files("text/uri-list")));
        assert_eq!(kind("application/x-thing\n"), None);
        assert_eq!(kind(""), None);
    }

    #[test]
    fn a_password_is_never_shared() {
        assert_eq!(kind("text/plain\nx-kde-passwordManagerHint\n"), None);
    }

    #[test]
    fn the_first_words() {
        assert_eq!(first_words("\n  Dear Ada,\nthank you"), Some("Dear Ada,".into()));
        assert_eq!(first_words(" \n\t\n"), None);
        let long = first_words(&"æ".repeat(80)).unwrap();
        assert_eq!(long.chars().count(), 61);
        assert!(long.ends_with('\u{2026}'));
    }

    #[test]
    fn a_file_of_ours_is_only_for_the_person() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nami-share-from-{}", std::process::id()));
        let file = write(&dir, TEXT_NAME, b"private").unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::read(&file).unwrap(), b"private");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
