//! Tests for what Settings writes via `setup::set_now` (`nami config json`): each edit must
//! give nami's strict YAML, read back the same in nami and the desktop, keep the rest of the
//! file (comments included) and be idempotent.

use super::{Kind, SETTINGS, as_text, niri_key};
use serde_json::{Value, json};

const MINE: &str = "# Ada's laptop: what's hers.
packages:
  - git:
      ~/.gitconfig:
        user:
          name: Ada Lovelace
          email: ada@example.com
  - geogebra   # for class
  - flathub:com.spotify.Client

# The desktop, as she likes it.
namios:
  appearance:
    look: dark   # easier at night
    wallpaper: '/home/ada/Pictures/Trip #2: Rome.jpg'  # hers
    glass: subtle
  dock:
    on: true
    pinned:
      - firefox
      - org.gnome.Nautilus
  power:
    quiet:
      when: hours
      percent: 60
      from: 22:00
      until: 08:30
    battery-screen-off: '10'
  bar:
    clock: '24'
    # The meters she watches.
    processor: true
  notifications:
    seconds: 6
  widgets:
    items:
      - kind: clock
        size: small
        at:
          - 0
          - 0
  components: []

env:
  EDITOR: nvim
  PYTHON_VERSION: '3.10'
aliases:
  ll: ls -la
";

fn files() -> Vec<(&'static str, String)> {
    let in_line = "# Mine.\npackages:\n- jq   # json\n- flathub:com.spotify.Client\nnamios:\n  dock:\n    pinned:\n    - firefox\n  components:\n  - https://example.com/p.git\n  keyboard:\n    layouts:\n    - us\n";
    vec![("empty", String::new()), ("a comment", "# Nothing here yet.\n".into()), ("Ada's", MINE.into()), ("Ada's, indented further", MINE.replace("\n  ", "\n    ")), ("in-line lists", in_line.into())]
}

fn values(kind: &Kind) -> Vec<Value> {
    match kind {
        Kind::Switch(_) => vec![json!(true), json!(false)],
        Kind::Flag(on, off) => vec![json!(on), json!(off)],
        Kind::Choice(choices, _) => choices.iter().map(|(v, _)| json!(v)).collect(),
        Kind::Step(steps, _, _) | Kind::Slider(steps, _, _) => steps.iter().map(|v| json!(v)).collect(),
    }
}

const TYPED: &[&str] = &[
    "Zürich", "København: Indre By", "yes", "no", "on", "off", "true", "null", "~", "", " lead", "trail ", "- dash", "#1 town", "a #b", "a: b", "a:b",
    "*star", "&and", "!bang", "%", "@at", "`tick", "'", "\"", "[x]", "{y}", "x]", "a, b", "3.10", "0x1F", "1e3", ".inf", "---", "...", "?", "|", ">",
    "C:\\Users", "22:00", "2026-12-01 22:00", "tab\there", "two\nlines", "two\nlines\n", " lead\nand more",
];

fn others() -> Vec<(Vec<&'static str>, Vec<Value>)> {
    let typed = || TYPED.iter().map(|t| json!(t)).collect::<Vec<_>>();
    let keys: Vec<Value> = ["Super+Shift+3", "Mod+Shift+S", "Ctrl+Alt+Delete", "F12", "print"].into_iter().map(Value::from).chain([",", "#", "[", "'", "\\", "`"].map(|k| json!(format!("Mod+{}", niri_key(k))))).collect();
    vec![
        (vec!["namios", "controls"], vec![json!({ "order": ["keep-awake", "timer", "vpn"], "off": [] }), json!({ "order": [], "off": ["vpn"] })]),
        (vec!["namios", "appearance", "wallpaper"], vec![json!("/etc/backgrounds/endeavour.jpg"), json!("/home/ada/Pictures/My trip: Rome #2.jpg"), json!("/home/ada/it's here.png")]),
        (vec!["namios", "appearance", "accent"], vec![json!("slate"), json!("blue")]),
        (vec!["namios", "appearance", "theme"], vec![json!("graphite"), json!(crate::themes::HIGH_CONTRAST)]),
        (vec!["namios", "shortcuts", "launcher"], keys),
        (vec!["namios", "keyboard", "layouts"], vec![json!(["us"]), json!(["us", "dk(mac)"]), json!(["dk(mac)"]), json!([])]),
        (vec!["namios", "startup"], vec![json!(["org.gnome.Nautilus", "com.mitchellh.ghostty"]), json!([])]),
        (vec!["namios", "weather", "place"], typed()),
        (vec!["namios", "components"], vec![json!(["https://github.com/ada/clock-component", "git@github.com:ada/x.git"]), json!([])]),
        (vec!["namios", "default-apps", "browser"], vec![json!("firefox"), json!("org.gnome.Epiphany")]),
        (vec!["namios", "notifications", "off"], vec![json!(["org.gnome.Calendar"]), json!([])]),
        (vec!["namios", "notifications", "quiet-until"], vec![json!("2026-12-01 22:00")]),
        (vec!["namios", "notifications", "focus"], vec![json!("sleep")]),
        (vec!["namios", "accessibility", "screen-reader"], vec![json!(true), json!(false)]),
        (vec!["namios", "night", "warmth"], vec![json!(2500), json!(3700), json!(5000)]),
        (vec!["namios", "dock", "pinned"], vec![json!(["firefox", "org.gnome.Nautilus", "org.gimp.GIMP"]), json!(["org.gnome.Nautilus"]), json!([])]),
        (vec!["namios", "widgets", "items"], vec![json!([{ "kind": "clock", "size": "small", "at": [0, 0] }, { "kind": "photos", "size": "large", "at": [2, 0], "folder": "~/Pictures/Trip #2" }]), json!([])]),
        (vec!["namios", "all-apps", "folders"], vec![json!([{ "name": "Games: Old & New", "apps": ["org.supertuxproject.SuperTux"] }])]),
        (vec!["namios", "backups", "on"], vec![json!(true), json!(false)]),
        (vec!["namios", "power", "lock-with-screen"], vec![json!(true), json!(false)]),
        (vec!["namios", "power", "lock-on-sleep"], vec![json!(true), json!(false)]),
        (vec!["env", "EDITOR"], typed()),
        (vec!["aliases", "ll"], vec![json!("ls -la"), json!("ls -la | less"), json!("echo 'hi: there' # not a comment")]),
    ]
}

fn edit(text: &str, op: &Value) -> Result<String, String> {
    // (A list is made in order, as `nami config json` does.)
    if let Some(all) = op.as_array() {
        return all.iter().try_fold(text.to_string(), |t, op| edit(&t, op));
    }
    let op = crate::config_edit::Op::from_json(&op.to_string()).map_err(|e| format!("{e:#}"))?;
    crate::config_edit::apply(text, &op).map_err(|e| format!("{e:#}"))
}

/// nami's strict reader.
fn read(text: &str) -> Result<Value, String> {
    let v = crate::yaml_text::from_str(text).map_err(|m| format!("line {}: {}", m.line, m.message))?;
    Ok(if v.is_null() { json!({}) } else { serde_json::to_value(v).unwrap() })
}

/// As namios/gui/desktop/settings.rs does.
fn desktop_reads(text: &str) -> Value {
    let v = crate::nami::yaml(text).map(|v| serde_json::to_value(v).unwrap()).unwrap_or(Value::Null);
    if v.is_null() { json!({}) } else { v }
}

fn meant(mut file: Value, op: &Value) -> Value {
    if let Some(all) = op.as_array() {
        return all.iter().fold(file, meant);
    }
    let (what, op) = op.as_object().unwrap().iter().next().unwrap();
    let path: Vec<&str> = op["path"].as_array().unwrap().iter().map(|k| k.as_str().unwrap()).collect();
    // Indexing Null by a key turns it into a map.
    fn slot<'a>(v: &'a mut Value, path: &[&str]) -> &'a mut Value {
        path.iter().fold(v, |v, k| &mut v[*k])
    }
    // Also removes parents left empty.
    fn unset(v: &mut Value, path: &[&str]) {
        let Some((last, under)) = path.split_last() else { return };
        let Some(m) = under.iter().try_fold(&mut *v, |v, k| v.get_mut(*k)).and_then(Value::as_object_mut) else { return };
        m.remove(*last);
        if m.is_empty() {
            unset(v, under);
        }
    }
    let value = op["value"].clone();
    match what.as_str() {
        "set" => *slot(&mut file, &path) = value,
        "unset" => unset(&mut file, &path),
        "add" => {
            let list = slot(&mut file, &path);
            if list.is_null() {
                *list = json!([]);
            }
            let list = list.as_array_mut().unwrap();
            if !list.contains(&value) {
                list.push(value);
            }
        }
        "remove" => {
            let left = path.iter().try_fold(&mut file, |v, k| v.get_mut(*k)).and_then(Value::as_array_mut).map(|list| {
                list.retain(|v| *v != value);
                list.len()
            });
            if left == Some(0) {
                unset(&mut file, &path);
            }
        }
        _ => unreachable!(),
    }
    file
}

fn comments(text: &str) -> Vec<&str> {
    text.lines().filter_map(|l| crate::config_edit::comment_start(l).map(|at| l[at..].trim())).collect()
}

fn check(file: &str, op: &Value) -> Result<(), String> {
    let text = edit(file, op).map_err(|e| format!("not written: {e}"))?;
    let got = read(&text).map_err(|e| format!("nami can't read what was written ({e}):\n{text}"))?;
    let strays: Vec<String> = crate::yaml_text::strays(&text).into_iter().map(|s| format!("line {}: {}", s.line, s.message)).collect();
    if !strays.is_empty() {
        return Err(format!("written in a way nami files leave out ({}):\n{text}", strays.join("; ")));
    }
    let want = meant(read(file).unwrap(), op);
    if got != want {
        return Err(format!("reads back as {got}, not {want}:\n{text}"));
    }
    if desktop_reads(&text)["namios"] != got["namios"] {
        return Err(format!("the desktop reads {} as {}:\n{text}", got["namios"], desktop_reads(&text)["namios"]));
    }
    // Removing an app also removes its comment.
    let (what, inner) = op.as_array().map_or(op, |all| &all[0]).as_object().unwrap().iter().next().unwrap();
    let (now, was) = (comments(&text), comments(file));
    if if what == "remove" { !now.iter().all(|c| was.contains(c)) } else { now != was } {
        return Err(format!("comments changed:\n{text}"));
    }
    // With the set key unset, both texts are identical.
    if what == "set" {
        let unset = json!({ "unset": { "path": inner["path"] } });
        let (a, b) = (edit(&text, &unset)?, edit(file, &unset)?);
        if a != b {
            return Err(format!("more changed than what was set:\n{text}\n--- without it:\n{a}\n--- the file without it:\n{b}"));
        }
    }
    let again = edit(&text, op)?;
    if again != text {
        return Err(format!("done again, it changed:\n{text}\n--- then:\n{again}"));
    }
    Ok(())
}

fn set_op(path: &[&str], value: &Value) -> Value {
    super::setup::edit_of(&json!(path), value)
}

#[test]
fn every_setting_writes_strict_yaml_that_reads_back() {
    let mut rows: Vec<(Vec<&str>, Vec<Value>)> = Vec::new();
    for s in SETTINGS {
        if !rows.iter().any(|(p, _)| p == s.path) {
            rows.push((s.path.to_vec(), values(&s.kind)));
        }
    }
    let settings = rows.len();
    rows.extend(others());
    rows.push((vec!["namios", "shortcuts", "launcher"], vec![Value::Null]));
    let (mut tried, mut wrong) = (0, Vec::new());
    for (name, file) in files() {
        for (path, values) in &rows {
            for value in values {
                tried += 1;
                if let Err(e) = check(&file, &set_op(path, value)) {
                    wrong.push(format!("{} = {value} in {name} file: {e}", path.join(".")));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} of {tried} edits went wrong:\n\n{}", wrong.len(), wrong.join("\n\n"));
    assert!(settings >= 80, "only {settings} of Settings' rows");
    let row_values: usize = rows[..settings].iter().map(|(_, v)| v.len()).sum();
    eprintln!("{settings} rows ({row_values} values) and {} other places, {tried} edits in {} files", rows.len() - settings, files().len());
}

#[test]
fn apps_added_and_removed() {
    let ops = [
        json!({ "add": { "path": ["packages"], "value": "gimp" } }),
        json!({ "add": { "path": ["packages"], "value": "flathub:org.gimp.GIMP" } }),
        json!({ "add": { "path": ["packages"], "value": { "python3": "3.12" } } }),
        json!({ "remove": { "path": ["packages"], "value": "geogebra" } }),
        json!({ "remove": { "path": ["packages"], "value": "flathub:com.spotify.Client" } }),
    ];
    let mut wrong = Vec::new();
    for (name, file) in files() {
        for op in &ops {
            if let Err(e) = check(&file, op) {
                wrong.push(format!("{op} in {name} file: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

#[test]
fn the_computers_file_too() {
    const SYSTEM: &str = "# The family's computer.\npackages:\n  - namios\nusers:\n  ada:\n    admin: true\ntimezone: Europe/Copenhagen  # home\n";
    let mut ops: Vec<Value> = TYPED.iter().filter(|t| !t.contains('\n')).map(|name| json!({ "set": { "path": ["users", "grace"], "value": { "child": true, "name": name } } })).collect();
    ops.extend([
        json!({ "set": { "path": ["users", "ada", "hours"], "value": "07:00-20:00" } }),
        json!({ "unset": { "path": ["users", "ada", "admin"] } }),
        json!({ "set": { "path": ["hostname"], "value": "adas-laptop" } }),
        json!({ "set": { "path": ["timezone"], "value": "America/Argentina/Buenos_Aires" } }),
        json!({ "set": { "path": ["files", "/etc/nami-backup.conf"], "value": { "to": "/run/media/ada/Backup: Disk #1", "when": "daily" } } }),
    ]);
    let mut wrong = Vec::new();
    for file in ["", SYSTEM] {
        for op in &ops {
            if let Err(e) = check(file, op) {
                wrong.push(format!("{op}: {e}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Hand-written values (unquoted number, quoted text) show as the same choice.
#[test]
fn settings_reads_what_people_write() {
    let mut wrong = Vec::new();
    for s in SETTINGS {
        let key = s.path.last().unwrap();
        for value in values(&s.kind) {
            let shown = |line: String| -> Option<Value> { read(&format!("{key}: {line}\n")).ok().map(|v| v[*key].clone()) };
            let forms = match &value {
                Value::String(t) => vec![t.clone(), format!("'{t}'"), format!("\"{t}\"")],
                v => vec![v.to_string()],
            };
            for form in forms {
                let now = shown(form.clone()).unwrap_or(Value::Null);
                let ok = match &value {
                    Value::Bool(b) => now.as_bool() == Some(*b),
                    Value::String(t) => as_text(&now).as_deref() == Some(t.as_str()),
                    _ => false,
                };
                if !ok {
                    wrong.push(format!("{}: `{key}: {form}` reads as {now}, not {value}", s.path.join(".")));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
