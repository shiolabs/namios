//! A system: everything one version of the computer is, in one folder,
//! `/nami/os/system-N`. Every program in it comes ready-built from
//! the binary cache; nami only writes the glue around them:
//!
//! - `sw/`: all the packages merged into one tree (bin, share, lib...).
//! - `etc/`: the configuration. At boot `activate` points `/etc/static` at
//!   it and links each file into /etc, keeping what people changed.
//! - `units/`: systemd's units, the packages' own plus nami's.
//! - `users/`: passwd, group and shadow for the first boot (after that
//!   they're the computer's own, so password changes stay).
//! - `init` (what the initrd starts), `activate`, `kernel`, `initrd`, and
//!   `packages`, the store paths it uses (so `nami gc` keeps them).
//!
//! The layout is the one nixpkgs' programs expect (they look for
//! /run/current-system/sw, /run/wrappers and /run/opengl-driver), so none
//! of them needs changing.

use std::collections::BTreeMap;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, ensure, Context, Result};

use crate::index::Index;
use crate::profile::Entry;
use crate::services::Service;
use crate::store::{Store, STORE_DIR};

mod boot;
pub mod boot_menu;
mod etc;
mod firmware;
mod sw;
mod switch;
mod missing;
mod units;

pub use etc::write_secrets;
pub(crate) use etc::{roles_file, roles_text};
pub(super) use firmware::FIRMWARE_MEMO;
use firmware::{compressed_firmware, made_firmware};
pub use switch::{changed_units, new_per_person, renamed_units, run_changed, start_new_per_person, watch, Watched};

/// Where namiOS's systems are, as its boot entries and its systems name them:
/// `/nami/os/system-N`. (namiOS always has /nami: nami's folder, or a link to it where it
/// couldn't move; an older system's entries name `/nix/var/nami/os`, its link to /nami.)
pub const OS_DIR: &str = "/nami/os";

/// namiOS's `/.hidden`: what Files and the file chooser don't show at `/` (GIO reads it, a
/// name a line; Ctrl+H shows them): /nix, the store, which nobody opens by hand. Put there
/// by the image, and by `activate` where there's no /.hidden (someone's own stays as it is).
pub const HIDDEN: &str = "nix\n";

/// In a system: the nami that made it (`0.26.1`), and so its namiOS's version, as the boot
/// splash says it ("Updating to namiOS 0.26.1"). Not in a system an older nami made.
pub const NAMI_VERSION_FILE: &str = boot_menu::RELEASE_FILE;

/// The systems' folder on the computer at `root`, wherever nami's folder is.
pub fn os_dir(root: &Path) -> PathBuf {
    crate::migrate::var_dir(root).join("os")
}

/// In a system: /etc/nami/computer.flat.nami, the whole computer in one
/// file, put there as a real file of root's and the admins' (`activate`
/// copies it; os-users gives it to them). Before, it was etc/nami/'s, for
/// everyone to read: see `keep_flat_private`.
pub const FLAT_FILE: &str = "copy/nami/computer.flat.nami";
/// Where older generations kept it.
pub const TRAY_FLAT_FILE: &str = "copy/tray/computer.flat.tray";
pub const OLD_FLAT_FILE: &str = "etc/tray/computer.flat.tray";
/// Each place a system's flat file has been, newest first.
pub const FLAT_FILES: &[&str] = &[FLAT_FILE, TRAY_FLAT_FILE, OLD_FLAT_FILE];

/// System `dir`'s flat file, from whichever of FLAT_FILES it is in.
pub fn read_flat(dir: &Path) -> std::io::Result<String> {
    let mut last = std::io::Error::from(std::io::ErrorKind::NotFound);
    for rel in FLAT_FILES {
        match std::fs::read_to_string(dir.join(rel)) {
            Ok(t) => return Ok(t),
            Err(e) => last = e,
        }
    }
    Err(last)
}
/// The admins' group (wheel), as a computer nami made has it.
pub const WHEEL: u32 = 1;
const CUR: &str = "/run/current-system";
const SW: &str = "/run/current-system/sw";

/// For building the image, not on it.
pub const TOOLS: &[&str] = &["busybox", "e2fsprogs.bin", "dosfstools", "mtools", "util-linux.bin", "dconf", "kmod"];

/// The packages a system is made of, as catalog names, in the order their
/// files win in `sw/`: as the files list them (base's first), but the ones
/// in `without`.
pub fn package_names(packages: &[String], without: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in packages {
        if !without.iter().any(|w| w == p) && !out.iter().any(|o| o == p) {
            out.push(p.clone());
        }
    }
    out
}

/// `name` or `name.output`: the store paths it means. A plain name gets
/// the package's main output and its programs (`bin`), when split.
pub fn resolve(index: &Index, spec: &str) -> Result<Vec<String>> {
    if let Ok(p) = index.get(spec) {
        let main = p.output_name.clone().unwrap_or_else(|| "out".into());
        let mut paths: Vec<String> = Vec::new();
        for o in [main.as_str(), "out", "bin"] {
            if let Some(Some(path)) = p.outputs.get(o)
                && !paths.contains(path) {
                    paths.push(path.clone());
                }
        }
        ensure!(!paths.is_empty(), "{spec}: the catalog has no files for it");
        return Ok(paths);
    }
    if let Some((attr, output)) = spec.rsplit_once('.')
        && let Ok(p) = index.get(attr) {
            return match p.outputs.get(output) {
                Some(Some(path)) => Ok(vec![path.clone()]),
                _ => bail!("{attr} has no output {output} (it has: {})", p.outputs.keys().cloned().collect::<Vec<_>>().join(", ")),
            };
        }
    index.get(spec).map(|_| Vec::new())
}

/// A person on the computer.
#[derive(Debug, Clone)]
pub struct Person {
    pub login: String,
    pub name: String,
    pub uid: u32,
    pub admin: bool,
    /// The shadow hash, or `!` (no password yet).
    pub password: String,
    /// Groups of their own (os.users.<them>.groups: `docker`), next to
    /// os.groups' (everyone's, admins').
    pub groups: Vec<String>,
    /// The keys they log in with over SSH (os.users.<them>.ssh-key).
    pub ssh_keys: Vec<String>,
    /// zsh or fish, in place of bash (os.users.<them>.login-shell).
    pub login_shell: Option<String>,
    /// A child (parental controls): in the children group.
    pub child: bool,
    /// A child's hours, as seconds after midnight (from, to).
    pub hours: Option<(u32, u32)>,
    /// The apps a child can't use, as package names.
    pub without: Vec<String>,
}

/// What a system is made from (`nami usb` and `nami apply` fill it in).
pub struct Spec<'a> {
    pub generation: u64,
    pub hostname: String,
    pub timezone: String,
    pub language: String,
    pub keyboard: String,
    pub desktops: Vec<String>,
    /// The login screen's service (`greetd`: greetd.service is display-manager.service).
    pub login_screen: Option<String>,
    /// What the system calls itself (None: nami, with nobody's name on it).
    pub distribution: Option<crate::config::computer::Distribution>,
    /// Which package fills each of a desktop's roles, by its session.
    pub roles: BTreeMap<String, crate::config::computer::Roles>,
    pub people: Vec<Person>,
    /// The packages, as catalog names (see [`package_names`]).
    pub packages: Vec<String>,
    /// Packages built here (recipes): name and store paths.
    pub built: Vec<(String, Vec<String>)>,
    /// Libraries swapped in the packages (`replace:`).
    pub replace: crate::replace::Plan,
    pub settings: Option<&'a crate::settings::Settings>,
    /// `os.files:` and `files:`, relative to `base` (the system file's folder).
    pub files: serde_yaml::Mapping,
    /// Services the packages bring to start with the computer, and at each
    /// person's login (`services: [- x.socket: { per-person: true }]`).
    pub start: Vec<String>,
    pub start_per_person: Vec<String>,
    /// `os.environment`.
    pub environment: Vec<(String, String)>,
    /// `os.wrappers`, `os.login`, `os.name-lookup`, `os.mask`, `os.build`.
    pub wrappers: Vec<String>,
    pub login: Vec<String>,
    /// `os.login-services` (a program and its rules) and `os.groups` (a
    /// group and who joins it).
    pub login_services: Vec<(String, String)>,
    pub groups: Vec<(String, String)>,
    pub name_lookup: Vec<String>,
    pub mask: Vec<String>,
    pub build: Vec<(String, String)>,
    /// `os.build-tools`, `os.early-boot`.
    pub build_tools: Vec<String>,
    pub early_boot: Vec<String>,
    /// `os.initrd-programs`, `os.initrd-modules`.
    pub initrd_programs: Vec<String>,
    pub initrd_modules: Vec<String>,
    /// `os.kernel-modules`, `os.firmware`, `os.graphics`: packages.
    pub kernel_modules: Vec<String>,
    /// The kernel's packages in nixpkgs (`linuxPackages`, `linuxPackages_zen`):
    /// its `.kernel`, and what's built for it.
    pub kernel: String,
    pub firmware: Vec<String>,
    pub graphics: Vec<String>,
    pub graphics_32bit: Vec<String>,
    /// `libraries:`: packages whose libraries programs built for other
    /// distributions find (nix-ld's, in sw/share/nix-ld/lib).
    pub libraries: Vec<String>,
    /// `boot.kernel-options`: more of the kernel's command line.
    pub kernel_options: Vec<String>,
    /// Whether software that isn't free may be built for it (`unfree: false` says no).
    pub unfree: bool,
    /// `os.units`: a unit's name and text.
    pub units: Vec<(String, String)>,
    pub base: &'a Path,
    pub services: Vec<Service>,
    /// The system file, for comments in what nami writes.
    pub source: String,
    /// The whole computer in one file (see [`crate::config::flat`]), for
    /// /etc/nami/computer.flat.nami.
    pub flat: String,
    /// The computer's own key, which opens its secrets (to check they open).
    pub secrets_key: PathBuf,
}

/// A file written into /run as the computer starts (`activate` runs `nami
/// os-secrets`): one with a secret in it, kept sealed in `secrets.json`, or
/// any file under /run.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SecretFile {
    /// Where it goes, under /run.
    pub path: String,
    /// Its name in the system file (an /etc path links to `path`).
    pub name: String,
    pub content: serde_yaml::Value,
    pub mode: u32,
    pub owner: Option<String>,
    pub group: Option<String>,
}

/// Where an /etc file with a secret in it really is.
pub const SECRETS_RUN: &str = "/run/nami/secrets";

/// A system's files with `reload:` or `restart:` (see [`Watched`]).
pub const ON_CHANGE: &str = "on-change.json";

/// The units a switch restarts (if they're running) when theirs changes:
/// the file's services and the ones packages start. One name a line.
pub const RESTART: &str = "restart";

/// A system written to disk, ready to go into the image or the store.
pub struct Built {
    /// `/nami/os/system-N`.
    pub path: String,
    /// The store paths it uses (with the kernel's).
    pub roots: Vec<String>,
    /// The kernel image (bzImage, ARM's Image), a store file.
    pub kernel: String,
    /// What the packages couldn't be (missing from the catalog, ...), said once.
    pub left_out: Vec<String>,
    /// What stays at the version the system before has, as its new one couldn't be had, said once.
    pub stays: Vec<String>,
    /// Of those left out, the ones left out because a binary cache couldn't be asked (the network).
    pub missed: Vec<String>,
    /// What it names and doesn't have (missing.rs), a line each.
    pub missing: Vec<String>,
    /// More of the kernel's command line, for its boot entries.
    pub kernel_options: Vec<String>,
}

/// In a system: its packages' names, each with its store paths (as they were before `replace`).
pub const PACKAGE_PATHS: &str = "package-paths.json";

/// The packages a system has, by name (one from before nami 0.54 doesn't say: none).
pub type Had = std::collections::BTreeMap<String, Vec<String>>;

pub fn had(system: &Path) -> Had {
    std::fs::read(system.join(PACKAGE_PATHS)).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
}

/// The paths `name` keeps when its new version gave `e`, with what to say: the ones the system
/// before has (`was`), when the new version couldn't be built or downloaded. (None when nami
/// refused it, or when a binary cache couldn't be asked: that may be the whole network.)
pub fn stays(store: &Store, was: &Had, name: &str, e: &anyhow::Error) -> Option<(Vec<String>, String)> {
    if e.downcast_ref::<Unreachable>().is_some() || !(crate::build::is_not_had(e) || e.downcast_ref::<NoneBuilt>().is_some()) {
        return None;
    }
    let paths = was.get(name).filter(|p| !p.is_empty() && p.iter().all(|p| store.is_valid(crate::store::base_name(p))))?;
    let version = crate::query::version_of(crate::store::base_name(&paths[0]).get(33..).unwrap_or_default());
    Some((paths.clone(), format!("{name} stays at {version}: its new version couldn't be had: {e:#}")))
}

/// Write the system `spec` describes into `dir` (a new folder on this
/// computer, which ends up as /nami/os/system-N). Fetches what's
/// missing from the store first.
/// `was`: the packages of the system before it.
pub fn build(store: &Store, index: &Index, spec: &Spec, dir: &Path, was: &Had) -> Result<Built> {
    let path = format!("{OS_DIR}/system-{}", spec.generation);
    let mut left_out = Vec::new();
    let mut missed = Vec::new();
    let mut kept = Vec::new();
    let builder = {
        let mut b = crate::build::Builder::new(store, index);
        b.allow_unfree = spec.unfree;
        b
    };
    // Each package's store paths; one that can't be had stays as it was, or is left out, said once.
    let mut get = |names: &[String]| -> Vec<(String, Vec<String>)> {
        let mut out = Vec::new();
        for name in names {
            match paths_of(store, index, &builder, name) {
                Ok(paths) => out.push((name.clone(), paths)),
                Err(e) => {
                    if let Some((paths, said)) = stays(store, was, name, &e) {
                        kept.push(said);
                        out.push((name.clone(), paths));
                        continue;
                    }
                    if unreachable(&e) {
                        missed.push(name.clone());
                    }
                    left_out.push(format!("{name}: {e:#}"));
                }
            }
        }
        out
    };
    // Firmware goes in compressed (the kernel reads it so): a third of the
    // size. Made once; the computer knows the one it came with, and its
    // original isn't needed again (nor built again, when it isn't free).
    let memo_dir = dir.parent().unwrap_or(dir).to_path_buf();
    let mut firmware: Vec<(String, String)> = Vec::new();
    let mut new_firmware = Vec::new();
    for name in &spec.firmware {
        let first = resolve(index, name).ok().and_then(|p| p.into_iter().next());
        match first.as_ref().and_then(|f| Some((f.clone(), made_firmware(store, f, &memo_dir)?))) {
            Some(made) => firmware.push(made),
            None => new_firmware.push(name.clone()),
        }
    }
    // Firmware, graphics and kernel modules are never left out: without them a
    // computer can start with no Wi-Fi or screen and still pass the login check.
    // (On ARM, a PC's own that ARM's catalog hasn't at all, Intel's media driver or 32-bit
    // graphics, is left out: it was never for this computer.)
    let absent: Vec<String> = spec.graphics.iter().chain(&spec.graphics_32bit).chain(&spec.kernel_modules).chain(&new_firmware).filter(|n| crate::cross::arm() && resolve(index, n).is_err()).cloned().collect();
    let must = |names: &[String]| -> Result<Vec<(String, Vec<String>)>> {
        names.iter().filter(|n| !absent.contains(n)).map(|name| paths_of(store, index, &builder, name).map(|p| (name.clone(), p)).map_err(|e| needed(name, e))).collect()
    };
    let firmware_pkgs = must(&new_firmware)?;
    let graphics = must(&spec.graphics)?;
    let graphics_32bit = must(&spec.graphics_32bit)?;
    let kernel_modules = must(&spec.kernel_modules)?;
    let mut pkgs = get(&spec.packages);
    // A library package's lib output too, where nixpkgs splits its libraries out (krb5.lib).
    let library_names: Vec<String> = spec
        .libraries
        .iter()
        .flat_map(|n| {
            let split = !n.contains('.') && index.get(n).is_ok_and(|p| p.outputs.get("lib").is_some_and(Option::is_some));
            std::iter::once(n.clone()).chain(split.then(|| format!("{n}.lib")))
        })
        .collect();
    let libraries = get(&library_names);
    left_out.extend(absent.iter().map(|n| format!("{n}: not for ARM computers")));
    pkgs.extend(spec.built.iter().cloned());
    let names: Had = pkgs.iter().chain(&libraries).cloned().collect();
    let packages = pkgs.iter_mut().map(|(n, p)| (n.as_str(), p)).collect();
    crate::replace::apply(&builder, index, spec.base, &spec.replace, packages)?;
    let kernel_pkg = index.get(&format!("{}.kernel", spec.kernel))?;
    let kernel_out = kernel_pkg.outputs.get("out").cloned().flatten().ok_or_else(|| anyhow!("the catalog's kernel has no files"))?;
    let modules = kernel_pkg.outputs.get("modules").cloned().flatten().ok_or_else(|| anyhow!("the catalog's kernel has no modules"))?;
    let mut tools: Vec<(String, Vec<String>)> = Vec::new();
    for t in TOOLS {
        tools.push((t.to_string(), resolve(index, t).with_context(|| format!("{t}, which building the system needs"))?));
    }
    for t in &spec.build_tools {
        if !tools.iter().any(|(a, _)| a == t) {
            tools.push((t.clone(), resolve(index, t).with_context(|| format!("os.build-tools: {t}"))?));
        }
    }
    for (_, paths) in &firmware_pkgs {
        store.realise(&paths[..1])?;
        firmware.push((paths[0].clone(), compressed_firmware(store, &paths[0], &memo_dir)?));
    }
    let mut wanted: Vec<String> = pkgs.iter().chain(&graphics).chain(&graphics_32bit).chain(&kernel_modules).chain(&libraries).flat_map(|(_, p)| p.clone()).collect();
    wanted.extend([kernel_out.clone(), modules.clone()]);
    wanted.extend(tools.iter().flat_map(|(_, p)| p.clone()));
    crate::say!("getting {} packages (only what's not here yet)", pkgs.len() + graphics.len() + graphics_32bit.len() + kernel_modules.len() + libraries.len() + 1);
    store.realise(&wanted)?;
    // Modules built for another kernel than the system's wouldn't load.
    let version = kernel_version(store, &modules)?;
    let mut extra_modules = Vec::new();
    for (name, paths) in kernel_modules {
        match paths.iter().find(|p| store.phys(&format!("{p}/lib/modules/{version}")).is_dir()) {
            Some(p) => extra_modules.push(p.clone()),
            None => {
                let theirs: Vec<String> = paths
                    .iter()
                    .flat_map(|p| std::fs::read_dir(store.phys(&format!("{p}/lib/modules"))).into_iter().flatten().flatten())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect();
                let theirs = if theirs.is_empty() { "none".to_string() } else { theirs.join(", ") };
                return Err(needed(&name, anyhow!("its modules are for kernel {theirs}, and the system's is {version} (the one for {}.kernel fits)", spec.kernel)));
            }
        }
    }

    if dir.symlink_metadata().is_ok() {
        crate::store::remove_tree(dir)?;
    }
    std::fs::create_dir_all(dir)?;
    // Which compressed firmware stands for which (image.rs tells the computer).
    std::fs::write(dir.join("firmware-from"), firmware.iter().map(|(from, made)| format!("{from} {made}\n")).collect::<String>())?;
    let graphics: Vec<String> = graphics.into_iter().flat_map(|(_, p)| p).collect();
    let graphics_32bit: Vec<String> = graphics_32bit.into_iter().flat_map(|(_, p)| p).collect();
    let made: Vec<String> = firmware.into_iter().map(|(_, made)| made).collect();
    let libraries: Vec<String> = libraries.into_iter().flat_map(|(_, p)| p).collect();
    let w = Writer { store, dir: dir.to_path_buf(), sys: path.clone(), pkgs, tools, firmware: made.clone(), graphics: graphics.clone(), graphics_32bit: graphics_32bit.clone(), modules: extra_modules.clone(), libraries: libraries.clone(), restart_on: Default::default() };
    // What couldn't be had is said with what it breaks (a setuid program no package has).
    w.write(spec, &kernel_out, &modules).map_err(|e| if left_out.is_empty() { e } else { e.context(format!("left out: {}", left_out.join("; "))) })?;
    let mut roots: Vec<String> = w.pkgs.iter().flat_map(|(_, p)| p.clone()).collect();
    roots.extend([kernel_out.clone(), modules.clone()]);
    // And what putting the system together takes (busybox for the initrd,
    // the files' tools: a few MB): kept, so the next one is made offline
    // too (an image's first start, with nobody's network yet).
    let tool_paths: Vec<String> = w.tools.iter().flat_map(|(_, p)| p.clone()).collect();
    for extra in made.into_iter().chain(graphics).chain(graphics_32bit).chain(extra_modules).chain(libraries).chain(tool_paths).chain(w.extra_roots()?) {
        if !roots.contains(&extra) {
            roots.push(extra);
        }
    }
    std::fs::write(dir.join("packages"), roots.join("\n") + "\n")?;
    std::fs::write(dir.join(PACKAGE_PATHS), serde_json::to_vec(&names)?)?;
    let missing = missing::System { dir, path: &path, phys: &|p| store.phys(p) }.missing();
    Ok(Built { path, roots, missing, kernel: format!("{kernel_out}/{}", crate::cross::kernel_file()), left_out, stays: kept, missed, kernel_options: spec.kernel_options.clone() })
}

/// A binary cache couldn't be asked about a package (no network, a server down).
#[derive(Debug)]
pub struct Unreachable;

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a binary cache couldn't be reached")
    }
}

/// nixpkgs couldn't build it, and it can't be built here.
#[derive(Debug)]
pub struct NoneBuilt(&'static str);

impl std::fmt::Display for NoneBuilt {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

/// Whether `e` came from the network rather than from the package: trying later may work.
pub fn unreachable(e: &anyhow::Error) -> bool {
    e.downcast_ref::<Unreachable>().is_some() || e.chain().any(|c| c.downcast_ref::<crate::net::Error>().is_some())
}

/// A package the computer can't do without couldn't be had: the build stops.
fn needed(name: &str, e: anyhow::Error) -> anyhow::Error {
    e.context(format!("{name} is needed to start this computer and couldn't be had; nothing was changed (to go on without it, add it to `exclude` in the system file)"))
}

/// Package `name`'s store paths. Software that isn't free isn't in the
/// binary cache: it's built here, from the catalog's build closure.
fn paths_of(store: &Store, index: &Index, builder: &crate::build::Builder, name: &str) -> Result<Vec<String>> {
    // A Python with its packages (`- python3: { with: [numpy] }`): made here, as anywhere.
    if let Some(spec) = crate::python_env::parse(name) {
        return Ok(crate::python_env::resolve(builder, index, &spec)?.paths);
    }
    let paths = resolve(index, name)?;
    let attr = if index.get(name).is_ok() { name } else { name.rsplit_once('.').map_or(name, |(a, _)| a) };
    let Ok(pkg) = index.get(attr) else { return Ok(paths) };
    if pkg.unfree && pkg.cache.is_none() && !paths.iter().all(|p| store.is_valid(crate::store::base_name(p))) {
        ensure!(pkg.closure.is_some(), NoneBuilt("it isn't free software, so the binary cache doesn't have it, and the catalog can't build it (`nami install` it once the computer is running)"));
        crate::say!("building {attr} (it isn't free software, so the binary cache doesn't have it)");
        builder.ensure_catalog(attr)?;
    } else if !pkg.unfree && !all_had(store, &paths)? {
        // nixpkgs' own build of it failed, so no cache has it: built here if
        // the catalog knows how, else left out (as `nami apply` does).
        if pkg.closure.is_none() && let Some(earlier) = index.newest_had(store, name, None) {
            crate::say!("{name} is at {}: no binary cache has {} yet, and nami can't build it here", crate::query::version_of(&earlier.name), crate::query::version_of(&pkg.name));
            return Ok(earlier.install_paths());
        }
        ensure!(pkg.closure.is_some(), NoneBuilt("no binary cache has it (nixpkgs couldn't build it), and the catalog has no way to build it here; a later catalog may have it"));
        crate::say!("building {attr} (no binary cache has it)");
        builder.ensure_catalog(attr)?;
    }
    Ok(paths)
}

/// Whether every path is here or in a binary cache; an error when a cache can't be asked or
/// answers badly signed (not "no cache has it").
fn all_had(store: &Store, paths: &[String]) -> Result<bool> {
    for p in paths {
        if !store.is_valid(crate::store::base_name(p)) && !store.in_a_cache(crate::store::base_name(p)).context(Unreachable)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The version of the kernel whose modules are at `modules` (their folder's name).
fn kernel_version(store: &Store, modules: &str) -> Result<String> {
    std::fs::read_dir(store.phys(&format!("{modules}/lib/modules")))
        .with_context(|| format!("reading {modules}"))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .next()
        .ok_or_else(|| anyhow!("no kernel modules in {modules}"))
}

struct Writer<'a> {
    store: &'a Store,
    dir: PathBuf,
    /// The system's own path, as the computer sees it.
    sys: String,
    pkgs: Vec<(String, Vec<String>)>,
    tools: Vec<(String, Vec<String>)>,
    /// The firmware (compressed), the graphics drivers, and the kernel
    /// modules that aren't the kernel's own: store paths.
    firmware: Vec<String>,
    graphics: Vec<String>,
    graphics_32bit: Vec<String>,
    modules: Vec<String>,
    /// `libraries:`' store paths, for programs built for other distributions.
    libraries: Vec<String>,
    /// The file's services' `restart-on:` files (for [`ON_CHANGE`]).
    restart_on: std::cell::RefCell<Vec<Watched>>,
}

impl Writer<'_> {
    /// The main store path of package `attr` (`name` or `name.output`).
    fn pkg(&self, attr: &str) -> Result<&str> {
        self.pkgs
            .iter()
            .chain(self.tools.iter())
            .find(|(a, _)| a == attr)
            .and_then(|(_, p)| p.first())
            .map(String::as_str)
            .ok_or_else(|| anyhow!("the system needs {attr}, and it isn't there"))
    }


    /// Where nsncd finds the NSS modules (systemd's, and mDNS for .local names).
    fn nss_path(&self) -> Result<String> {
        let dirs: Vec<String> = self
            .all()
            .map(|p| format!("{p}/lib"))
            .filter(|l| std::fs::read_dir(self.phys(l)).is_ok_and(|r| r.flatten().any(|e| e.file_name().to_string_lossy().starts_with("libnss_"))))
            .collect();
        Ok(dirs.join(":"))
    }


    /// Every package path, in order.
    fn all(&self) -> impl Iterator<Item = &String> {
        self.pkgs.iter().flat_map(|(_, p)| p.iter())
    }

    /// The programs the packages' D-Bus services and autostart files start
    /// from /run/wrappers/bin (NixOS's place for them), in the order found.
    fn run_wrappers_wanted(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for p in self.all() {
            for dir in ["share/dbus-1/services", "etc/xdg/autostart"] {
                let Ok(entries) = std::fs::read_dir(self.phys(&format!("{p}/{dir}"))) else { continue };
                let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
                files.sort();
                for f in files {
                    let Ok(text) = std::fs::read_to_string(&f) else { continue };
                    for (_, rest) in text.match_indices("/run/wrappers/bin/").map(|(i, _)| ((), &text[i + 18..])) {
                        let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).collect();
                        if !name.is_empty() && !out.contains(&name) {
                            out.push(name);
                        }
                    }
                }
            }
        }
        out
    }

    fn put(&self, rel: &str, mode: u32, data: impl AsRef<[u8]>) -> Result<()> {
        let dest = self.dir.join(rel);
        std::fs::create_dir_all(dest.parent().unwrap())?;
        // Made with its mode from the start: users/shadow is never readable by others, even for a moment.
        crate::store::write_atomic_mode(&dest, data.as_ref(), mode)
    }

    /// A symlink at `rel`; the first one made for a path stays.
    fn link(&self, rel: &str, target: &str) -> Result<()> {
        let dest = self.dir.join(rel);
        if dest.symlink_metadata().is_ok() {
            return Ok(());
        }
        std::fs::create_dir_all(dest.parent().unwrap())?;
        symlink(target, &dest).with_context(|| format!("linking {rel}"))
    }

    /// A store path's file on this computer.
    fn phys(&self, logical: &str) -> PathBuf {
        self.store.phys(logical)
    }

    /// Run a program from the store (`tool` like `glib.dev`, `bin`
    /// like `glib-compile-schemas`).
    fn run(&self, tool: &str, bin: &str, args: &[&str], env: &[(&str, &str)]) -> Result<()> {
        let program = self.phys(&format!("{}/bin/{bin}", self.pkg(tool)?));
        let out = std::process::Command::new(&program).args(args).envs(env.iter().copied()).output().with_context(|| format!("running {bin}"))?;
        ensure!(out.status.success(), "{bin} failed: {}", String::from_utf8_lossy(&out.stderr).trim());
        Ok(())
    }

    fn extra_roots(&self) -> Result<Vec<String>> {
        // Store paths nami made for the system (the file's services).
        let f = self.dir.join("extra-roots");
        Ok(std::fs::read_to_string(&f).map(|s| s.lines().map(String::from).collect()).unwrap_or_default())
    }

    fn write(&self, spec: &Spec, kernel: &str, modules: &str) -> Result<()> {
        let graphical = !spec.desktops.is_empty();
        self.sw()?;
        self.other_linuxes()?;
        self.link("kernel", &format!("{kernel}/{}", crate::cross::kernel_file()))?;
        self.kernel_modules(modules)?;
        self.link("systemd", self.pkg("systemd")?)?;
        // Firmware, and the graphics drivers (where programs look for them:
        // /run/opengl-driver): one package is linked, more are merged.
        self.joined("firmware", &self.firmware)?;
        self.joined("opengl-driver", &self.graphics)?;
        self.joined("opengl-driver-32", &self.graphics_32bit)?;
        // The early archives first (uncompressed, as the kernel wants them), then nami's.
        let mut initrd = Vec::new();
        for rel in &spec.early_boot {
            let rel = rel.trim_start_matches('/');
            let found = self.all().map(|p| self.phys(&format!("{p}/{rel}"))).find(|f| f.is_file());
            // Intel's and AMD's microcode (base's boot.microcode): an ARM computer has neither.
            if found.is_none() && crate::cross::arm() && rel.ends_with("-ucode.img") {
                continue;
            }
            let found = found.ok_or_else(|| anyhow!("os.early-boot: {rel}: none of the packages has it"))?;
            initrd.extend(std::fs::read(found)?);
        }
        let mut programs = Vec::new();
        for rel in &spec.initrd_programs {
            let rel = rel.trim_start_matches('/');
            let p = self.all().find(|p| self.phys(&format!("{p}/{rel}")).is_file());
            programs.push(p.map(|p| (p.to_string(), rel.to_string())).ok_or_else(|| anyhow!("os.initrd-programs: {rel}: none of the packages has it"))?);
        }
        // e2fsck: the root is checked before it's mounted (busybox has none).
        if let Ok(e2fsprogs) = self.pkg("e2fsprogs.bin") {
            programs.push((e2fsprogs.to_string(), "bin/e2fsck".to_string()));
        }
        initrd.extend(super::initrd::build(self.store, modules, self.pkg("busybox")?, &programs, &spec.initrd_modules)?);
        self.put("initrd", 0o444, initrd)?;
        self.put("version", 0o444, format!("{}\n", spec.generation))?;
        // Which nami made it: the boot menu's title says so ("namiOS 0.26.0 · ...").
        self.put(boot_menu::RELEASE_FILE, 0o444, format!("{}\n", crate::selfupdate::CURRENT))?;
        self.scripts(spec)?;
        self.units(spec)?;
        self.etc(spec)?;
        // EGL's external platforms (Wayland, GBM...) the graphics drivers
        // bring, where EGL looks for them (NVIDIA's EGL does).
        let platforms = "share/egl/egl_external_platform.d";
        if self.graphics.iter().any(|p| self.phys(&format!("{p}/{platforms}")).is_dir()) {
            self.link("etc/egl/egl_external_platform.d", &format!("/run/opengl-driver/{platforms}"))?;
        }
        self.users(spec)?;
        if graphical {
            self.desktops(spec)?;
        }
        self.own_files(spec)?;
        self.start_units(spec)?;
        self.built_files(spec)?;
        self.package_etc()?;
        Ok(())
    }

    /// `os.build`: files worked out from what's installed, by a command.
    fn built_files(&self, spec: &Spec) -> Result<()> {
        if spec.build.is_empty() {
            return Ok(());
        }
        let packages: Vec<String> = self.all().map(|p| self.phys(p).to_string_lossy().into_owned()).collect();
        let tools = ["coreutils", "gnugrep", "gnused", "findutils"].iter().copied().chain(spec.build_tools.iter().map(String::as_str));
        let path = tools.map(|p| self.pkg(p).map(|s| format!("{}/bin", self.phys(s).display()))).collect::<Result<Vec<_>>>()?.join(":");
        let bash = self.phys(&format!("{}/bin/bash", self.pkg("bash")?));
        for (path_in_etc, run) in &spec.build {
            let rel = crate::etc::check_path(path_in_etc)?.trim_start_matches("/etc/").to_string();
            let out = self.dir.join(".build-out");
            // (What its tools say, only if it fails: glib-compile-schemas' notes aren't news.)
            let said = std::process::Command::new(&bash)
                .args(["-euc", run])
                .env_clear()
                .env("PATH", &path)
                .env("packages", packages.join(" "))
                .env("out", &out)
                .current_dir(&self.dir)
                .stdin(std::process::Stdio::null())
                .output()
                .with_context(|| format!("os.build.{path_in_etc}"))?;
            let tail = || {
                let text = String::from_utf8_lossy(&said.stderr).into_owned() + &String::from_utf8_lossy(&said.stdout);
                let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                lines[lines.len().saturating_sub(8)..].join("\n")
            };
            ensure!(said.status.success() && out.symlink_metadata().is_ok(), "os.build.{path_in_etc}: the command failed\n{}", tail());
            let dest = self.dir.join("etc").join(&rel);
            if dest.symlink_metadata().is_ok() {
                crate::store::remove_tree(&dest)?;
            }
            std::fs::create_dir_all(dest.parent().unwrap())?;
            std::fs::rename(&out, &dest)?;
            read_only(&dest)?;
        }
        Ok(())
    }

}

/// The store paths `system-N` (a folder on this computer) uses.
pub fn roots_of(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("packages")).map(|s| s.lines().filter(|l| l.starts_with(STORE_DIR)).map(String::from).collect()).unwrap_or_default()
}

/// The systems on this computer (`/nami/os/system-N`), oldest first.
pub fn generations(root: &Path) -> Vec<u64> {
    let mut out: Vec<u64> = std::fs::read_dir(os_dir(root))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix("system-")?.parse().ok())
        .collect();
    out.sort();
    out
}

/// A built file read-only, or a built folder and everything in it.
fn read_only(p: &Path) -> Result<()> {
    let meta = p.symlink_metadata()?;
    if meta.is_dir() {
        for e in std::fs::read_dir(p)?.flatten() {
            read_only(&e.path())?;
        }
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o555))?;
    } else if meta.is_file() {
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o444))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_unit_kept_off_isnt_written_too() {
        let mask = ["nami-update.timer".to_string(), "gcr-ssh-agent.socket".to_string()];
        assert!(super::units::is_masked("nami-update.timer", &mask));
        assert!(super::units::is_masked("user/gcr-ssh-agent.socket", &mask));
        assert!(!super::units::is_masked("nami-update.service", &mask));
        assert!(!super::units::is_masked("nami-update.service.d/notify.conf", &mask));
    }

    #[test]
    fn firmware_says_its_size() {
        // The kernel loads a compressed firmware only if its frame says how
        // big it unpacks to (else -22, and the GPU, Wi-Fi and the rest go without).
        let data: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8 ^ (i / 997) as u8).collect();
        let z = compress_firmware(&data).unwrap();
        assert_eq!(zstd::zstd_safe::get_frame_content_size(&z).unwrap(), Some(data.len() as u64));
        assert_eq!(zstd::decode_all(&z[..]).unwrap(), data);
    }

    use super::*;
    use super::etc::{dconf_group, pam_value, schema_ids};
    use super::firmware::compress_firmware;
    use super::sw::normalize;
    use super::units::{exec_program, unit_place};

    #[test]
    fn everyones_settings_go_to_each_schemas_path() {
        let xml = r#"<schemalist><schema id="org.gnome.system.proxy" path="/system/proxy/"><key name="mode" type="s"/></schema>
<schema id="org.gnome.settings-daemon.plugins.media-keys.custom-keybinding"><key name="name" type="s"/></schema></schemalist>"#;
        let paths: std::collections::HashMap<String, String> = schema_ids(xml).into_iter().collect();
        assert_eq!(paths.len(), 1, "a relocatable one has no path");
        assert_eq!(dconf_group("org.gnome.system.proxy", &paths), "system/proxy");
        assert_eq!(dconf_group("org.gnome.desktop.interface", &paths), "org/gnome/desktop/interface");
        assert_eq!(dconf_group("org.gnome.settings-daemon.plugins.media-keys.custom-keybinding:/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/", &paths), "org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0");
    }

    #[test]
    fn a_switch_restarts_the_units_it_changes() {
        let tmp = std::env::temp_dir().join(format!("nami-changed-units-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        // Two systems: each unit a link into the store (within root), or a file.
        let unit = |sys: &str, name: &str, text: &str| {
            let store = tmp.join(format!("nix/store/{sys}-{name}"));
            std::fs::create_dir_all(store.parent().unwrap()).unwrap();
            std::fs::write(&store, text).unwrap();
            let at = tmp.join(sys).join("units/system").join(name);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(format!("/nix/store/{sys}-{name}"), at).unwrap();
        };
        for (sys, web, env) in [("old", "ExecStart=/a/web", "a"), ("new", "ExecStart=/b/web", "a")] {
            unit(sys, "web.service", web);
            unit(sys, "same.service", "ExecStart=/x");
            unit(sys, "sync@.service", "ExecStart=/s");
            std::fs::create_dir_all(tmp.join(sys).join("units/system/sync@.service.d")).unwrap();
            std::fs::write(tmp.join(sys).join("units/system/sync@.service.d/50-nami.conf"), if sys == "new" { "Environment=B" } else { env }).unwrap();
        }
        unit("new", "added.service", "ExecStart=/n");
        std::fs::write(tmp.join("new").join(RESTART), "web.service\nsame.service\nsync@ada.service\nadded.service\n").unwrap();
        // The unit changed, and the instance's drop-in; not the same one, or the new one.
        assert_eq!(changed_units(&tmp, &tmp.join("old"), &tmp.join("new")), vec!["web.service", "sync@ada.service"]);
        // tray's units nami has by its name now: those (not the daemon, nor one it has as tray's still).
        for (sys, names) in [("old", ["tray-update.timer", "tray-daemon.service", "tray-sync.service"]), ("new", ["nami-update.timer", "nami-daemon.service", "tray-sync.service"])] {
            std::fs::create_dir_all(tmp.join(sys).join("etc/systemd/system")).unwrap();
            for n in names {
                std::fs::write(tmp.join(sys).join("etc/systemd/system").join(n), "").unwrap();
            }
        }
        assert_eq!(renamed_units(&tmp.join("old"), &tmp.join("new")), vec!["tray-update.timer"]);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn the_per_person_units_a_switch_adds() {
        let tmp = std::env::temp_dir().join(format!("nami-per-person-{}", std::process::id()));
        for (sys, units) in [("old", vec!["sockets.target.wants/a.socket"]), ("new", vec!["sockets.target.wants/a.socket", "sockets.target.wants/model.socket", "graphical-session.target.requires/b.service"])] {
            for u in units {
                let at = tmp.join(sys).join("units/user").join(u);
                std::fs::create_dir_all(at.parent().unwrap()).unwrap();
                std::os::unix::fs::symlink("/nowhere", at).unwrap();
            }
            std::fs::write(tmp.join(sys).join("units/user/a.socket"), "").unwrap();
        }
        let pair = |t: &str, u: &str| (t.to_string(), u.to_string());
        assert_eq!(new_per_person(&tmp.join("old"), &tmp.join("new")), [pair("graphical-session.target", "b.service"), pair("sockets.target", "model.socket")]);
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// Files doesn't show /nix at `/`: activate writes /.hidden where there's none (as the image
    /// has it), and someone's own stays as it is. And what boots names nami at /nami.
    #[test]
    fn nix_is_hidden_and_someones_own_hidden_stays() {
        assert_eq!(HIDDEN, "nix\n");
        let boot = include_str!("boot.rs");
        let line = boot.lines().find(|l| l.contains("[ -e /.hidden ]")).unwrap().replace("{{", "{").replace("}}", "}");
        assert!(!boot.contains("/nix/var/nami") && boot.contains("/nami/bin/nami os-users"));
        let d = std::env::temp_dir().join(format!("nami-hidden-test-{}", std::process::id()));
        for (theirs, after) in [(None, HIDDEN), (Some("Desktop\n"), "Desktop\n")] {
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            if let Some(t) = theirs {
                std::fs::write(d.join(".hidden"), t).unwrap();
            }
            let ok = std::process::Command::new("sh").arg("-c").arg(line.replace("/.hidden", &d.join(".hidden").display().to_string())).status().unwrap();
            assert!(ok.success());
            assert_eq!(std::fs::read_to_string(d.join(".hidden")).unwrap(), after);
            if theirs.is_none() {
                assert_eq!(std::fs::metadata(d.join(".hidden")).unwrap().permissions().mode() & 0o777, 0o644);
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn units_for_the_computer_and_for_each_person() {
        assert_eq!(unit_place("avahi-daemon.service").unwrap(), "units/system/avahi-daemon.service");
        assert_eq!(unit_place("gdm.service.d/nami.conf").unwrap(), "units/system/gdm.service.d/nami.conf");
        assert_eq!(unit_place("user/notes.path").unwrap(), "units/user/notes.path");
        assert_eq!(unit_place("user/ibus.service.d/x.conf").unwrap(), "units/user/ibus.service.d/x.conf");
        for bad in ["notes", "user/notes", "user/", "a/b/c.service", "user/user/x.service", "../x.service"] {
            assert!(unit_place(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn env_values_for_pam() {
        assert_eq!(pam_value("$XDG_RUNTIME_DIR/gnupg/S.gpg-agent.ssh"), "${XDG_RUNTIME_DIR}/gnupg/S.gpg-agent.ssh");
        assert_eq!(pam_value("${HOME}/bin:$HOME/.local/bin"), "@{HOME}/bin:@{HOME}/.local/bin");
        assert_eq!(pam_value("less -R"), "less -R");
        assert_eq!(pam_value("costs $5"), "costs \\$5");
    }

    #[test]
    fn package_order_and_without() {
        let p = package_names(&["systemd".into(), "git".into(), "totem".into(), "git".into(), "htop".into()], &["totem".into()]);
        assert_eq!(p, ["systemd", "git", "htop"]);
    }

    #[test]
    fn the_program_a_menu_entry_starts() {
        assert_eq!(exec_program("discord %U").as_deref(), Some("discord"));
        assert_eq!(exec_program("\"/nix/store/abc-steam/bin/steam\" %U").as_deref(), Some("/nix/store/abc-steam/bin/steam"));
        // Started through another program: no path names it apart.
        for through in ["env GDK_BACKEND=x11 code", "sh -c 'x'", "/run/current-system/sw/bin/bash -c y", "flatpak run org.x"] {
            assert_eq!(exec_program(through), None, "{through}");
        }
        assert_eq!(exec_program(""), None);
    }

    #[test]
    fn people_and_their_groups() {
        let tmp = std::env::temp_dir().join(format!("nami-users-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let store = Store::open_direct_readonly(&tmp).unwrap();
        let w = Writer { store: &store, dir: tmp.join("sys"), sys: "/nami/os/system-1".into(), pkgs: Vec::new(), tools: Vec::new(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), modules: Vec::new(), libraries: Vec::new(), restart_on: Default::default() };
        let person = |login: &str, uid, admin| Person { login: login.into(), name: login.to_uppercase(), uid, admin, password: format!("$6$x${login}"), groups: if login == "bob" { vec!["docker".into()] } else { Vec::new() }, ssh_keys: if login == "ann" { vec!["ssh-ed25519 AAAA one".into(), "ssh-ed25519 AAAA two".into()] } else { Vec::new() }, login_shell: (login == "ann").then(|| "zsh".into()), child: login == "bob", hours: None, without: Vec::new() };
        let files = serde_yaml::Mapping::new();
        let spec = Spec {
            generation: 1, hostname: "t".into(), timezone: "UTC".into(), language: "en_US.UTF-8".into(), keyboard: "us".into(),
            desktops: vec!["niri".into()], login_screen: None, distribution: None, roles: Default::default(), people: vec![person("ann", 1000, true), person("bob", 1001, false)], packages: Vec::new(),
            settings: None, files, base: &tmp, services: Vec::new(), start: Vec::new(), start_per_person: Vec::new(), environment: Vec::new(), wrappers: Vec::new(), login: Vec::new(), login_services: Vec::new(), groups: vec![("audio".into(), "everyone".into()), ("lpadmin".into(), "admins".into())], name_lookup: Vec::new(), mask: Vec::new(), build: Vec::new(), build_tools: Vec::new(), early_boot: Vec::new(), initrd_programs: Vec::new(), initrd_modules: Vec::new(), kernel_modules: Vec::new(), kernel: "linuxPackages".into(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), libraries: Vec::new(), kernel_options: Vec::new(), unfree: true, units: Vec::new(), source: "t".into(), flat: String::new(), built: Vec::new(), replace: Default::default(), secrets_key: tmp.join("key"),
        };
        w.users(&spec).unwrap();
        let read = |f: &str| std::fs::read_to_string(tmp.join("sys/users").join(f)).unwrap();
        let (passwd, group, shadow) = (read("passwd"), read("group"), read("shadow"));
        assert!(passwd.contains("ann:x:1000:100:ANN:/home/ann:") && !passwd.contains("gdm"));
        assert!(group.contains("wheel:x:1:ann\n"));
        // Children are in theirs (the parental controls' login rule is theirs).
        assert!(group.contains("children:x:500:bob\n"), "{group}");
        // Groups are joined through sysusers: admins' only by admins, a
        // person's own (os.users.bob.groups) by them. Each made first, before anyone's in it.
        // Their keys from another computer, one to a line; nobody else has a file.
        assert_eq!(std::fs::read_to_string(tmp.join("sys/etc/ssh/authorized_keys.d/ann")).unwrap(), "ssh-ed25519 AAAA one\nssh-ed25519 AAAA two\n");
        assert!(!tmp.join("sys/etc/ssh/authorized_keys.d/bob").exists());
        let joins = std::fs::read_to_string(tmp.join("sys/etc/sysusers.d/zz-nami-people.conf")).unwrap();
        assert_eq!(joins, "g audio -\ng lpadmin -\nm ann wheel\nm ann audio\nm ann lpadmin\nm bob audio\nm bob docker\n");
        // Subordinate IDs for containers: 65536 each, from 100000.
        let subuid = std::fs::read_to_string(tmp.join("sys/users/subuid")).unwrap();
        assert_eq!(subuid, "ann:100000:65536\nbob:165536:65536\n");
        // Everyone in passwd has a shadow line; only the people a password.
        assert_eq!(passwd.lines().count(), shadow.lines().count());
        assert!(shadow.contains("bob:$6$x$bob:") && shadow.contains("nobody:!:"));
        assert_eq!(std::fs::metadata(tmp.join("sys/users/shadow")).unwrap().permissions().mode() & 0o777, 0o600);
        // Nobody yet (namiOS as anyone downloads it): the groups are there all the same, for the
        // devices' udev rules as it starts.
        std::fs::remove_file(tmp.join("sys/etc/sysusers.d/zz-nami-people.conf")).unwrap();
        w.users(&Spec { people: Vec::new(), ..spec }).unwrap();
        assert_eq!(std::fs::read_to_string(tmp.join("sys/etc/sysusers.d/zz-nami-people.conf")).unwrap(), "g audio -\ng lpadmin -\n");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn a_packages_compiled_zsh_files_stay_out_of_etc() {
        // zsh's package: its own zshenv compiled (which sources /etc/zshenv) and the note
        // beside it. In /etc, zsh would read that in place of /etc/zshenv: itself, forever.
        let tmp = std::env::temp_dir().join(format!("nami-package-etc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let zsh = "/nix/store/00000000000000000000000000000000-zsh-5.9";
        for f in ["etc/zshenv.zwc", "etc/zshenv_zwc_is_used", "etc/zsh/zshrc.zwc", "etc/zsh/thing.conf", "etc/other.conf"] {
            let p = tmp.join(zsh.trim_start_matches('/')).join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        let store = Store::open_direct_readonly(&tmp).unwrap();
        let w = Writer { store: &store, dir: tmp.join("sys"), sys: "/nami/os/system-1".into(), pkgs: vec![("zsh".into(), vec![zsh.into()])], tools: Vec::new(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), modules: Vec::new(), libraries: Vec::new(), restart_on: Default::default() };
        w.package_etc().unwrap();
        let etc = tmp.join("sys/etc");
        assert_eq!(std::fs::read_link(etc.join("other.conf")).unwrap(), Path::new(&format!("{zsh}/etc/other.conf")));
        assert!(etc.join("zsh/thing.conf").symlink_metadata().is_ok());
        for gone in ["zshenv.zwc", "zshenv_zwc_is_used", "zsh/zshrc.zwc"] {
            assert!(etc.join(gone).symlink_metadata().is_err(), "{gone}");
        }
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn a_package_takes_anothers_place() {
        let tmp = std::env::temp_dir().join(format!("nami-over-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let s = |n: &str, c: char| format!("/nix/store/{}-{n}", c.to_string().repeat(32));
        let (loupe, ours, other) = (s("loupe-51.0", 'a'), s("namios-image-viewer-51.0", 'b'), s("other-1", 'c'));
        let (over, dbus) = (format!("{ours}/share/namios/over"), "share/dbus-1/services");
        for f in [format!("{loupe}/bin/loupe"), format!("{loupe}/{dbus}/loupe.service"), format!("{other}/bin/other"), format!("{over}/bin/loupe"), format!("{over}/bin/absent"), format!("{over}/{dbus}/loupe.service")] {
            let p = tmp.join(&f[1..]);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "x").unwrap();
        }
        let store = Store::open_direct_readonly(&tmp).unwrap();
        let tree = |dir: &str, pkgs: &[&String]| {
            let pkgs = pkgs.iter().map(|p| (p.to_string(), vec![p.to_string()])).collect();
            let w = Writer { store: &store, dir: tmp.join(dir), sys: "/nami/os/system-1".into(), pkgs, tools: Vec::new(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), modules: Vec::new(), libraries: Vec::new(), restart_on: Default::default() };
            w.sw().unwrap();
            tmp.join(dir).join("sw")
        };
        let to = |p: std::path::PathBuf| std::fs::read_link(p).unwrap().to_string_lossy().into_owned();
        for (dir, pkgs) in [("one", [&loupe, &ours, &other]), ("two", [&other, &ours, &loupe])] {
            let sw = tree(dir, &pkgs);
            assert_eq!(to(sw.join("bin/loupe")), format!("{over}/bin/loupe"));
            assert_eq!(to(sw.join(dbus).join("loupe.service")), format!("{over}/{dbus}/loupe.service"));
            assert_eq!(to(sw.join("bin/other")), format!("{other}/bin/other"));
            assert!(sw.join("bin/absent").symlink_metadata().is_err());
        }
        // Without Loupe there's no Image Viewer.
        assert!(tree("three", &[&ours, &other]).join("bin/loupe").symlink_metadata().is_err());
        assert!(tmp.join(&loupe[1..]).join("bin/loupe").is_file());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    /// A desktop's shell is wanted by its own compositor's unit and by nothing else, and who fills
    /// each role is in /etc/nami-os/desktops; one whose service isn't there is refused.
    #[test]
    fn a_shell_starts_with_its_compositor() {
        let tmp = std::env::temp_dir().join(format!("nami-roles-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("sys/units/user")).unwrap();
        std::fs::write(tmp.join("sys/units/user/dms.service"), "[Service]\nExecStart=/bin/true\n[Install]\nWantedBy=graphical-session.target\n").unwrap();
        let store = Store::open_direct_readonly(&tmp).unwrap();
        let w = Writer { store: &store, dir: tmp.join("sys"), sys: "/nami/os/system-1".into(), pkgs: Vec::new(), tools: Vec::new(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), modules: Vec::new(), libraries: Vec::new(), restart_on: Default::default() };
        let spec = |compositor: &str, service: &str| Spec {
            generation: 1, hostname: "t".into(), timezone: "UTC".into(), language: "en_US.UTF-8".into(), keyboard: "us".into(),
            desktops: Vec::new(), login_screen: None, distribution: None, packages: Vec::new(), people: Vec::new(),
            roles: serde_yaml::from_str(&format!("niri: {{ package: dux, compositor: {{ package: namios-niri, session: niri{compositor} }}, shell: {{ package: dux, service: {service} }}, lock-screen: {{ package: dux, command: dms lock }}, notifications: {{ package: dux }} }}")).unwrap(),
            settings: None, files: Default::default(), base: &tmp, services: Vec::new(), start: Vec::new(), start_per_person: Vec::new(), environment: Vec::new(), wrappers: Vec::new(), login: Vec::new(), login_services: Vec::new(), groups: Vec::new(), name_lookup: Vec::new(), mask: Vec::new(), build: Vec::new(), build_tools: Vec::new(), early_boot: Vec::new(), initrd_programs: Vec::new(), initrd_modules: Vec::new(), kernel_modules: Vec::new(), kernel: "linuxPackages".into(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), libraries: Vec::new(), kernel_options: Vec::new(), unfree: true, units: Vec::new(), source: "t".into(), flat: String::new(), built: Vec::new(), replace: Default::default(), secrets_key: tmp.join("key"),
        };
        let wants = |unit: &str| tmp.join(format!("sys/units/user/{unit}.wants/dms.service"));
        w.start_units(&spec(", unit: niri.service", "dms")).unwrap();
        assert_eq!(std::fs::read_link(wants("niri.service")).unwrap(), std::path::Path::new("../dms.service"));
        assert!(wants("graphical-session.target").symlink_metadata().is_err(), "another desktop's session would start it too");
        // A compositor without a unit of its own.
        w.start_units(&spec("", "dms")).unwrap();
        assert!(wants("graphical-session.target").symlink_metadata().is_ok());
        // The compositor itself, that starts its bar.
        w.start_units(&spec(", unit: niri.service", "niri")).unwrap();
        let e = w.start_units(&spec(", unit: niri.service", "dmz")).unwrap_err().to_string();
        assert_eq!(e, "dux: provides: shell: dmz.service: none of the packages has this user service");
        assert_eq!(etc::roles_text(&spec("", "dms").roles["niri"]), "desktop dux\ncompositor namios-niri\nshell dux\nshell-service dms.service\nlock-screen dux\nlock-command dms lock\nnotifications dux\n");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    // An owner nobody on the computer is: said as it's built, not at the next start.
    #[test]
    fn a_files_owner_is_someone() {
        let tmp = std::env::temp_dir().join(format!("nami-owner-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let store = Store::open_direct_readonly(&tmp).unwrap();
        let w = Writer { store: &store, dir: tmp.join("sys"), sys: "/nami/os/system-1".into(), pkgs: Vec::new(), tools: Vec::new(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), modules: Vec::new(), libraries: Vec::new(), restart_on: Default::default() };
        let spec = |files: &str| Spec {
            generation: 1, hostname: "t".into(), timezone: "UTC".into(), language: "en_US.UTF-8".into(), keyboard: "us".into(),
            desktops: Vec::new(), login_screen: None, distribution: None, roles: Default::default(), packages: Vec::new(),
            people: vec![Person { login: "ada".into(), name: "Ada".into(), uid: 1000, admin: true, password: "$6$x$y".into(), groups: Vec::new(), ssh_keys: Vec::new(), login_shell: None, child: false, hours: None, without: Vec::new() }],
            settings: None, files: serde_yaml::from_str(files).unwrap(), base: &tmp, services: Vec::new(), start: Vec::new(), start_per_person: Vec::new(), environment: Vec::new(), wrappers: Vec::new(), login: Vec::new(), login_services: Vec::new(), groups: Vec::new(), name_lookup: Vec::new(), mask: Vec::new(), build: Vec::new(), build_tools: Vec::new(), early_boot: Vec::new(), initrd_programs: Vec::new(), initrd_modules: Vec::new(), kernel_modules: Vec::new(), kernel: "linuxPackages".into(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), libraries: Vec::new(), kernel_options: Vec::new(), unfree: true, units: Vec::new(), source: "t".into(), flat: String::new(), built: Vec::new(), replace: Default::default(), secrets_key: tmp.join("key"),
        };
        let e = w.own_files(&spec("/run/x.conf: { content: 'a', owner: grace }\n")).unwrap_err().to_string();
        assert!(e.contains("files./run/x.conf: owner: no user grace"), "{e}");
        w.own_files(&spec("/run/x.conf: { content: 'a', owner: ada }\n")).unwrap();
        w.own_files(&spec("/etc/sysusers.d/caddy.conf: 'u caddy - \"Caddy\"'\n/run/x.conf: { content: 'a', owner: caddy }\n")).unwrap();
        w.own_files(&spec("/run/x.conf: { content: 'a', owner: '1000' }\n")).unwrap();
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn files_with_secrets_go_to_run() {
        let tmp = std::env::temp_dir().join(format!("nami-secret-files-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let store = Store::open_direct_readonly(&tmp).unwrap();
        let w = Writer { store: &store, dir: tmp.join("sys"), sys: "/nami/os/system-1".into(), pkgs: Vec::new(), tools: Vec::new(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), modules: Vec::new(), libraries: Vec::new(), restart_on: Default::default() };
        let key = crate::secrets::computer_key_at(&tmp.join("root"));
        let public = crate::secrets::make_age_key(&key, "test").unwrap();
        let psk = crate::secrets::marked_for("hunter22", &public);
        let token = crate::secrets::marked_for("tok-123", &public);
        let files: serde_yaml::Mapping = serde_yaml::from_str(&format!(
            "/run/NetworkManager/system-connections/home.nmconnection:\n  connection: {{ id: home, type: wifi }}\n  wifi-security: {{ key-mgmt: wpa-psk, psk: '{psk}' }}\n/etc/app/token: {{ content: '{token}', mode: '0640' }}\n/etc/plain.conf: 'x = 1'\n"
        )).unwrap();
        let mut spec_files = files.clone();
        let spec = |files: serde_yaml::Mapping, key: PathBuf| Spec {
            generation: 1, hostname: "t".into(), timezone: "UTC".into(), language: "en_US.UTF-8".into(), keyboard: "us".into(),
            desktops: Vec::new(), login_screen: None, distribution: None, roles: Default::default(), people: Vec::new(), packages: Vec::new(),
            settings: None, files, base: &tmp, services: Vec::new(), start: Vec::new(), start_per_person: Vec::new(), environment: Vec::new(), wrappers: Vec::new(), login: Vec::new(), login_services: Vec::new(), groups: Vec::new(), name_lookup: Vec::new(), mask: Vec::new(), build: Vec::new(), build_tools: Vec::new(), early_boot: Vec::new(), initrd_programs: Vec::new(), initrd_modules: Vec::new(), kernel_modules: Vec::new(), kernel: "linuxPackages".into(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), libraries: Vec::new(), kernel_options: Vec::new(), unfree: true, units: Vec::new(), source: "t".into(), flat: String::new(), built: Vec::new(), replace: Default::default(), secrets_key: key,
        };
        w.own_files(&spec(files, key.clone())).unwrap();
        // The system has them sealed; its /etc links into /run.
        let kept = std::fs::read_to_string(tmp.join("sys/secrets.json")).unwrap();
        assert!(!kept.contains("hunter22") && !kept.contains("tok-123") && kept.contains("/run/nami/secrets/etc/app/token"));
        assert_eq!(std::fs::read_link(tmp.join("sys/etc/app/token")).unwrap(), Path::new("/run/nami/secrets/etc/app/token"));
        assert!(std::fs::read_to_string(tmp.join("sys/etc/plain.conf")).unwrap().contains("x = 1"));
        // As it starts: opened into /run, private.
        let root = tmp.join("root");
        write_secrets(&root, &tmp.join("sys")).unwrap();
        let nm = root.join("run/NetworkManager/system-connections/home.nmconnection");
        assert!(std::fs::read_to_string(&nm).unwrap().contains("[wifi-security]\nkey-mgmt = wpa-psk\npsk = hunter22\n"));
        assert_eq!(std::fs::metadata(&nm).unwrap().permissions().mode() & 0o777, 0o600);
        let tok = root.join("run/nami/secrets/etc/app/token");
        assert_eq!(std::fs::read_to_string(&tok).unwrap(), "tok-123");
        assert_eq!(std::fs::metadata(&tok).unwrap().permissions().mode() & 0o777, 0o640);
        // A system without one: it goes.
        spec_files.remove("/etc/app/token");
        w.own_files(&spec(spec_files, key.clone())).unwrap();
        write_secrets(&root, &tmp.join("sys")).unwrap();
        assert!(!tok.exists() && nm.exists());
        // A file in /run without a secret (an open Wi-Fi network), and what
        // to run when a switch changes one.
        let marker = tmp.join("reloaded");
        let files: serde_yaml::Mapping = serde_yaml::from_str(&format!(
            "/run/NetworkManager/system-connections/cafe.nmconnection: {{ content: {{ wifi: {{ ssid: cafe }} }}, mode: '0600', reload: 'echo r >> {}' }}\n/etc/app.conf: {{ content: 'a', restart: app.service }}\n",
            marker.display()
        )).unwrap();
        w.own_files(&spec(files, key.clone())).unwrap();
        let watched: Vec<_> = watch(&root, &[&tmp.join("sys")]).into_iter().filter(|(w, _)| w.path.starts_with("/run/")).collect();
        assert_eq!(watched.len(), 1);
        assert_eq!(watched[0].1, None);
        write_secrets(&root, &tmp.join("sys")).unwrap();
        let cafe = root.join("run/NetworkManager/system-connections/cafe.nmconnection");
        assert_eq!(std::fs::read_to_string(&cafe).unwrap(), "[wifi]\nssid = cafe\n");
        assert_eq!(std::fs::metadata(&cafe).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!nm.exists());
        let said = run_changed(&root, &watched);
        assert!(said[0].contains("cafe.nmconnection changed: echo r"), "{said:?}");
        // Nothing changed: nothing runs.
        let watched: Vec<_> = watch(&root, &[&tmp.join("sys")]).into_iter().filter(|(w, _)| w.path.starts_with("/run/")).collect();
        write_secrets(&root, &tmp.join("sys")).unwrap();
        assert!(run_changed(&root, &watched).is_empty());
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "r\n");
        // A computer that can't open it: said before anything changes.
        let other = tmp.join("other.key");
        crate::secrets::make_age_key(&other, "test").unwrap();
        let e = w.own_files(&spec(serde_yaml::from_str(&format!("/run/x: '{token}'")).unwrap(), other)).unwrap_err().to_string();
        assert!(e.contains("files./run/x: this computer (t) can't open its secret") && e.contains("nami secret allow t age1"), "{e}");
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    // One package's new version that can't be built or downloaded: the one the system before has
    // stays, while it's still in the store. What nami refused, or a cache that can't be asked, isn't that.
    #[test]
    fn a_package_stays_at_the_version_before() {
        let tmp = std::env::temp_dir().join(format!("nami-stays-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let store = Store::open_direct(&tmp, false).unwrap();
        std::fs::write(tmp.join("x"), "x").unwrap();
        let path = store.add_path(&tmp.join("x"), "geogebra-6.1").unwrap();
        let gone = "/nix/store/00000000000000000000000000000000-gone-1".to_string();
        let system = tmp.join("system-1");
        std::fs::create_dir_all(&system).unwrap();
        assert!(had(&system).is_empty(), "a system from before says nothing");
        std::fs::write(system.join(PACKAGE_PATHS), serde_json::to_vec(&Had::from([("geogebra".to_string(), vec![path.clone()]), ("gone".to_string(), vec![gone])])).unwrap()).unwrap();
        let was = had(&system);
        let built = || anyhow!("geogebra-6.2 didn't build (exit status: 1); full log: /l");
        let (paths, said) = stays(&store, &was, "geogebra", &built()).unwrap();
        assert_eq!(paths, [path]);
        assert!(said.starts_with("geogebra stays at 6.1: its new version couldn't be had: "), "{said}");
        assert!(stays(&store, &was, "geogebra", &anyhow!("status 429").context("fetching https://example.org/x.svg")).is_some());
        assert!(stays(&store, &was, "geogebra", &anyhow!(NoneBuilt("no binary cache has it"))).is_some());
        assert!(stays(&store, &was, "gone", &built()).is_none(), "not in the store any more");
        assert!(stays(&store, &was, "new", &built()).is_none());
        assert!(stays(&store, &was, "geogebra", &anyhow!("unfree")).is_none());
        assert!(stays(&store, &was, "geogebra", &anyhow!("fetching https://cache: timed out").context(Unreachable)).is_none());
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    // No network: firmware, graphics and kernel modules stop the build (never a computer
    // without Wi-Fi or a screen); other packages are marked as missed, which an update refuses.
    #[test]
    fn what_the_computer_needs_is_never_left_out() {
        let tmp = std::env::temp_dir().join(format!("nami-needed-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let store = Store::open_direct(&tmp, false).unwrap();
        // A cache that can't be read: what a network that's down looks like here.
        std::fs::write(tmp.join("not-a-dir"), "").unwrap();
        std::fs::write(crate::layout::nixos_mirror(&store.var_dir()), format!("file://{}/not-a-dir", tmp.display())).unwrap();
        store.reload_caches().unwrap();
        let catalog = serde_json::json!({
            "linux-firmware": {"name": "linux-firmware-1", "outputs": {"out": "/nix/store/00000000000000000000000000000000-linux-firmware-1"}},
            "mesa": {"name": "mesa-1", "outputs": {"out": "/nix/store/11111111111111111111111111111111-mesa-1"}},
        });
        let index = Index::from_json(&store, catalog.to_string().as_bytes()).unwrap();
        let spec = |firmware: Vec<String>, graphics: Vec<String>| Spec {
            generation: 1, hostname: "t".into(), timezone: "UTC".into(), language: "en_US.UTF-8".into(), keyboard: "us".into(),
            desktops: Vec::new(), login_screen: None, distribution: None, roles: Default::default(), people: Vec::new(), packages: Vec::new(),
            settings: None, files: serde_yaml::Mapping::new(), base: &tmp, services: Vec::new(), start: Vec::new(), start_per_person: Vec::new(), environment: Vec::new(), wrappers: Vec::new(), login: Vec::new(), login_services: Vec::new(), groups: Vec::new(), name_lookup: Vec::new(), mask: Vec::new(), build: Vec::new(), build_tools: Vec::new(), early_boot: Vec::new(), initrd_programs: Vec::new(), initrd_modules: Vec::new(), kernel_modules: Vec::new(), kernel: "linuxPackages".into(), firmware, graphics, graphics_32bit: Vec::new(), libraries: Vec::new(), kernel_options: Vec::new(), unfree: false, units: Vec::new(), source: "t".into(), flat: String::new(), built: Vec::new(), replace: Default::default(), secrets_key: tmp.join("key"),
        };
        let dir = tmp.join("os/system-1");
        let e = build(&store, &index, &spec(vec!["linux-firmware".into()], Vec::new()), &dir, &Had::new()).err().expect("no firmware, no system");
        assert!(format!("{e:#}").contains("linux-firmware is needed to start this computer"), "{e:#}");
        assert!(unreachable(&e), "{e:#}");
        let e = build(&store, &index, &spec(Vec::new(), vec!["mesa".into()]), &dir, &Had::new()).err().expect("no graphics, no system");
        assert!(format!("{e:#}").contains("mesa is needed"), "{e:#}");
        // An ordinary package: the lookup's error says it was the network.
        let e = all_had(&store, &["/nix/store/11111111111111111111111111111111-mesa-1".to_string()]).unwrap_err();
        assert!(unreachable(&e));
        assert!(!unreachable(&anyhow!("no package mesa in the catalog")));
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn normalizes() {
        assert_eq!(normalize("/nix/store/a/lib/../share/./x"), "/nix/store/a/share/x");
    }
}
