//! The components in the Share sheet: those whose `share` block takes what's shared. One's panel
//! opens with it in the line of data the block names.

use std::path::{Path, PathBuf};

use crate::component_files::{self, Component};
use crate::share_apps::Gets;

/// More text than this isn't put in a component's data.
const MOST: u64 = 64 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Text(String),
    /// A web address alone.
    Link(String),
    Image(PathBuf),
}

#[derive(Clone)]
pub struct Target {
    pub component: Component,
    line: String,
    what: What,
}

impl Target {
    /// What its line gets. A picture of ours goes with the sheet, so the component gets a copy.
    pub fn given(&self, gets: Gets) -> std::io::Result<Vec<(String, String)>> {
        let value = match &self.what {
            What::Text(t) | What::Link(t) => t.clone(),
            What::Image(file) => {
                let gets = if gets == Gets::CopyInDownloads { gets } else { Gets::Them };
                gets.files(std::slice::from_ref(file))?.swap_remove(0).to_string_lossy().into_owned()
            }
        };
        Ok(vec![(self.line.clone(), value)])
    }
}

/// Of one file: its text if it's a text file, else the picture it is.
fn what(files: &[PathBuf]) -> Option<What> {
    let [file] = files else { return None };
    let ending = file.extension()?.to_str()?.to_lowercase();
    if ["png", "jpg", "jpeg", "webp", "gif", "tiff", "bmp"].contains(&ending.as_str()) {
        return Some(What::Image(file.clone()));
    }
    if !["txt", "md"].contains(&ending.as_str()) || std::fs::metadata(file).ok()?.len() > MOST {
        return None;
    }
    of_text(&std::fs::read_to_string(file).ok()?)
}

/// A web address alone.
pub fn is_link(text: &str) -> bool {
    (text.starts_with("https://") || text.starts_with("http://")) && !text.contains(|c: char| c.is_whitespace() || c.is_control())
}

fn of_text(text: &str) -> Option<What> {
    let text = text.trim();
    (!text.is_empty()).then(|| if is_link(text) { What::Link(text.into()) } else { What::Text(text.into()) })
}

/// The line it goes into; a link is text too.
fn line<'a>(share: &'a std::collections::BTreeMap<String, String>, what: &What) -> Option<&'a String> {
    match what {
        What::Text(_) => share.get("text"),
        What::Link(_) => share.get("link").or_else(|| share.get("text")),
        What::Image(_) => share.get("image"),
    }
}

/// Reads files: not on the main thread. `on`: the components the person has turned on.
pub fn for_files(files: &[PathBuf], on: &[String]) -> Vec<Target> {
    let Some(what) = what(files) else { return Vec::new() };
    let mut all: Vec<Target> = component_files::all()
        .into_iter()
        .filter(|p| p.on(on))
        .filter_map(|component| {
            let line = line(&component.program.as_ref()?.program.share, &what)?.clone();
            Some(Target { component, line, what: what.clone() })
        })
        .collect();
    all.sort_by_key(|t| t.component.name.to_lowercase());
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_links_and_pictures() {
        assert_eq!(of_text(" https://namios.dev/components\n"), Some(What::Link("https://namios.dev/components".into())));
        assert_eq!(of_text("See https://namios.dev"), Some(What::Text("See https://namios.dev".into())));
        assert_eq!(of_text("  \n"), None);
        assert_eq!(what(&[Path::new("/a/b.PNG").into()]), Some(What::Image("/a/b.PNG".into())));
        assert_eq!(what(&[Path::new("/a/b.png").into(), Path::new("/a/c.png").into()]), None);
        assert_eq!(what(&[Path::new("/a/b.pdf").into()]), None);
    }

    #[test]
    fn the_line_it_goes_into() {
        let share = |of: &[(&str, &str)]| of.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let (link, text) = (What::Link("https://a.b".into()), What::Text("a".into()));
        assert_eq!(line(&share(&[("text", "phrase")]), &link).map(String::as_str), Some("phrase"));
        assert_eq!(line(&share(&[("text", "phrase"), ("link", "address")]), &link).map(String::as_str), Some("address"));
        assert_eq!(line(&share(&[("link", "address")]), &text), None);
        assert_eq!(line(&share(&[("text", "phrase")]), &What::Image("/a.png".into())), None);
    }
}
