//! namiOS's commands, added to nami's command line. Run from main.rs's `run()` after
//! the places are set up, before the daemon and the store lock.

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use clap::{FromArgMatches, Subcommand};

use crate::profile::{self, Profiles};
use crate::store::{self, Store};

#[derive(Subcommand)]
pub(crate) enum OsCommand {
    /// Make a USB drive that starts namiOS
    ///
    /// Make a USB drive that boots the namiOS computer a system file
    /// describes (`nami new laptop --from namios` makes one): a config
    /// repo (github:you/cfg/laptop: its computer laptop), a folder, or the file
    Usb {
        #[arg(required_unless_present = "list")]
        config: Option<String>,
        /// List the USB drives and removable disks plugged in, and stop
        #[arg(long)]
        list: bool,
        /// Progress (and --list) as JSON lines, for nami-gui
        #[arg(long)]
        json: bool,
        /// The new computer's passwords (for whoever has none) from stdin: a login:password line each
        #[arg(long)]
        password_stdin: bool,
        /// Write it onto this USB drive (a whole disk, like /dev/sdb; it's erased)
        #[arg(long)]
        to: Option<PathBuf>,
        /// Copy the image to this file instead (for a VM, or another tool)
        #[arg(long)]
        out: Option<PathBuf>,
        /// Don't ask before erasing the USB drive
        #[arg(long)]
        yes: bool,
        /// No image: the system for a VM, into this folder (its kernel,
        /// initrd and a root disk; the VM shares the store). For tests/vm-quick.sh
        #[arg(long, conflicts_with_all = ["to", "out"])]
        system_only: Option<PathBuf>,
        /// An image anyone may download: nobody on it yet (namiOS's login
        /// screen asks at the first start), no secrets, and no Secure Boot
        /// key of its own (each computer makes one)
        #[arg(long, conflicts_with = "password_stdin")]
        for_anyone: bool,
    },
    /// Make an ISO that starts namiOS, to try and install
    ///
    /// Make an ISO of the namiOS computer a system file describes, with
    /// everything it needs on it (no network to install): for a VM, Ventoy, or a
    /// USB drive (Rufus, balenaEtcher, dd). It starts namiOS to try, changes kept
    /// in memory only, and Install namiOS puts the computer on a disk. A file
    /// with nobody in it makes one for anyone: installing asks who
    Iso {
        /// The system file, or a computer's folder, or a config repo's
        config: String,
        /// Where the ISO goes
        #[arg(long)]
        out: PathBuf,
        /// Progress as JSON lines, for nami-gui
        #[arg(long)]
        json: bool,
        /// The new computer's passwords (for whoever has none) from stdin: a login:password line each
        #[arg(long)]
        password_stdin: bool,
        /// The kind of computer it's for: x86_64 or aarch64 (ARM). This computer's if not said
        #[arg(long, value_name = "ARCH")]
        arch: Option<String>,
    },
    /// Install this namiOS computer onto a disk
    ///
    /// Put this computer (one `nami usb` made, started from its USB drive)
    /// onto a disk of its own: its people, files, apps and settings come
    /// along. The disk is erased; with Windows on it, it asks whether to
    /// keep Windows and install next to it. Without a disk, lists them
    InstallTo {
        /// The whole disk, like /dev/nvme0n1 or /dev/sda
        disk: Option<PathBuf>,
        /// Don't ask (with Windows on the disk, say --next-to-windows or --whole-disk too)
        #[arg(long)]
        yes: bool,
        /// Encrypt the disk (it asks for a password at every start; scripts:
        /// NAMI_DISK_PASSWORD)
        #[arg(long)]
        encrypt: bool,
        /// Keep Windows: install next to it, in free space or room made on C:
        #[arg(long, conflicts_with = "whole_disk")]
        next_to_windows: bool,
        /// Erase the whole disk, Windows too
        #[arg(long)]
        whole_disk: bool,
        /// Next to Windows: how much space this computer gets, like 120G
        #[arg(long, requires = "next_to_windows")]
        size: Option<String>,
        /// The disks there are, as JSON, and the room this computer needs (for nami-gui)
        #[arg(long)]
        list: bool,
        /// Progress as JSON lines (for nami-gui)
        #[arg(long)]
        json: bool,
        /// Encrypt it, with the password on stdin (for nami-gui)
        #[arg(long, conflicts_with = "person_stdin")]
        password_stdin: bool,
        /// From namiOS's ISO: who's first on the installed computer, as JSON on
        /// stdin (login, name, password, language, keyboard, timezone); its first
        /// start makes them (for nami-gui's Install namiOS)
        #[arg(long)]
        person_stdin: bool,
        /// From namiOS's ISO: install the computer in this folder (its
        /// system.nami, and <login>/user.nami): the installed computer
        /// becomes it, with its apps from the network once it has one
        #[arg(long)]
        seed: Option<PathBuf>,
    },
    /// List a computer file's checks, for tests
    ///
    /// A system file's checks, for tests (name, command, expected; tab-separated)
    #[command(hide = true)]
    OsChecks { file: PathBuf },
    /// List a computer's packages' store paths
    ///
    /// The store paths a computer's packages are, as `nami usb` would put
    /// them together, without fetching or building anything; with the time
    /// it took on stderr (what the site's speed comparison measures)
    #[command(hide = true)]
    OsPaths { file: PathBuf },
    /// Write an image onto a USB drive
    ///
    /// Write an image onto a USB drive (root; `nami usb --to` runs it)
    #[command(hide = true)]
    UsbWrite {
        image: PathBuf,
        device: PathBuf,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        json: bool,
    },
    /// Write a system's secret files into /run
    ///
    /// Write the files with secrets in them a system needs, into /run (as it starts)
    #[command(hide = true)]
    OsSecrets { system: PathBuf },
    /// Match the computer's people to a system
    ///
    /// Bring the computer's people (/etc/passwd, group, shadow) in line with a system (as it's activated)
    #[command(hide = true)]
    OsUsers { system: PathBuf },
    /// Take others' files out of a person's own
    ///
    /// As a person (root starts it for each, as the computer updates or starts): what of others
    /// they kept from when everyone could read it taken out of their own files
    #[command(hide = true)]
    OsOwnFiles,
    /// Set up the first person on a new computer
    ///
    /// The first person on a computer from an image for anyone (namiOS's
    /// login screen, at its first start): JSON on stdin (login, name,
    /// password, hostname, language, keyboard, timezone); they're an admin.
    /// Only while nobody is on it
    #[command(hide = true)]
    FirstPerson,
    /// Set a new password for an expired one
    ///
    /// Someone's password has expired, and the login screen (greetd can't change one) asked them
    /// for a new one: JSON on stdin (login, password, new). passwd checks the one there is
    #[command(hide = true)]
    NewPassword,
    /// Take the namiOS Installer's seed
    ///
    /// A seed the namiOS Installer left on the boot partition (nami-seed/:
    /// system.nami, user.nami or a config repo's address): taken into
    /// /var/lib/nami/seed for the first start (root, as the computer starts)
    #[command(hide = true)]
    SeedTake,
    /// Set up namiOS's session from its ISO
    ///
    /// namiOS started from its ISO: its session's person, logged in at once,
    /// and a system.nami on a USB drive to install (root, as it starts:
    /// namios-live.service)
    #[command(hide = true)]
    LiveStart,
    /// Start an earlier version once
    ///
    /// Start an earlier version of this computer at the next start, once (one the boot menu
    /// has; `nami history --system` lists them): the time after, the newest starts again.
    /// Settings › History › Start an Earlier Version… runs it
    StartOnce {
        /// The version (its number in `nami history --system`)
        version: u64,
    },
    /// Write the boot menu's titles
    ///
    /// Title each version in the boot menu with when it was made and what changed, the
    /// newest marked, and one that didn't start (root; nami-boot-menu.service, as the
    /// computer starts)
    #[command(hide = true)]
    BootMenu,
    /// Wait for a new version's login screen
    ///
    /// A start the boot menu counts (a new version's first): done once the login screen has
    /// drawn, or someone's desktop is up; after 90 seconds without, the version isn't marked
    /// good and the computer restarts into the one before (root; nami-login-check.service)
    #[command(hide = true)]
    LoginCheck,
    /// Show the boot menu after an unfinished start
    ///
    /// At every start (root; nami-boot-finished.service): with --arm, early, the boot menu is
    /// asked for at the next start (10 seconds, then the version that starts by itself); then,
    /// once the login screen has drawn or someone's desktop is up, however long that takes,
    /// it's taken back. A start that freezes or is turned off before shows the menu next time
    #[command(hide = true)]
    BootFinished {
        /// Ask for the boot menu at the next start (before the login screen)
        #[arg(long)]
        arm: bool,
    },
    /// Say an update's namiOS on the boot splash
    ///
    /// A start the boot menu counts, of a namiOS the version before wasn't: "Updating to
    /// namiOS 0.26.1" under the mark as it starts (root; nami-boot-message.service)
    #[command(hide = true)]
    BootMessage,
    /// Apply the seed after the first start
    ///
    /// After the first start: the seed's system.nami (or config repo) with
    /// the first person's answers on it, applied once there's a network;
    /// then the seed goes (root; nami-seed.service)
    #[command(hide = true)]
    SeedFinish,
    /// Write, check and preview a desktop component
    ///
    /// Write a component for the bar, the desktop and Settings. `new` makes a
    /// package with one, `check` runs it everywhere it shows and says what's
    /// wrong, `preview` draws it into a picture. How to write one: the skill
    /// namios-components
    #[command(disable_help_flag = true, alias = "plugin")]
    Component {
        /// new <name>, check [folder], preview [folder] or functions
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
}

/// Listed in the namiOS group of `nami help --all`, and of `nami help` on namiOS.
pub const HELP_GROUP: &[&str] = &["usb", "iso", "install-to", "start-once", "component"];

/// Examples under their `--help`.
pub const EXAMPLES: &[(&str, &[(&str, &str)])] = &[
    ("usb", &[
        ("List the USB drives plugged in", "nami usb --list"),
        ("Make one from your config repo", "nami usb github:ada/nami-config/laptop --to /dev/sdb"),
    ]),
    ("iso", &[
        ("An ISO of your computer, everything on it", "nami iso github:ada/nami-config/laptop --out laptop.iso"),
        ("A computer's folder", "nami iso ./laptop --out laptop.iso"),
    ]),
];

/// Run by the login screen through the daemon at the first start.
pub const FIRST_PERSON: &str = "first-person";
/// Run by the login screen, for a password that expired.
pub const NEW_PASSWORD: &str = "new-password";

/// Lets only the login screen (user greeter, not an admin) run `nami first-person` and
/// `nami new-password` as root. None: neither.
pub(crate) fn daemon_allows(args: &[String], uid: u32, name: &str) -> Option<Result<()>> {
    let what = args.first().map(String::as_str).filter(|a| [FIRST_PERSON, NEW_PASSWORD].contains(a))?;
    Some((|| {
        ensure!(uid == 0 || name == "greeter", "only the login screen runs nami {what}");
        ensure!(args.len() == 1, "nami {what} takes its answers on stdin, nothing else");
        Ok(())
    })())
}

pub(crate) fn run(root: &Path, m: &clap::ArgMatches) -> Result<()> {
    match OsCommand::from_arg_matches(m)? {
        // nami-gui draws it with the desktop's own components, so it's all there.
        OsCommand::Component { args } => {
            use std::os::unix::process::CommandExt;
            Err(std::process::Command::new("nami-gui").arg("component").args(args).exec()).context("starting nami-gui, which draws components")
        }
        OsCommand::SeedTake => {
            ensure!(profile::is_root(), "this runs as root, as the computer starts");
            super::seed::take(root)?;
            super::seed::first_start(root)
        }
        OsCommand::LiveStart => {
            ensure!(profile::is_root(), "this runs as root, as the computer starts");
            super::live::start(root)
        }
        // Before the store lock: the applies it runs take it themselves.
        OsCommand::SeedFinish => {
            ensure!(profile::is_root(), "this runs as root (nami-seed.service)");
            super::cmd::seed_finish(root)
        }
        OsCommand::OsSecrets { system } => super::write_secrets(&system),
        // Admins only, through the daemon.
        OsCommand::StartOnce { .. } if !profile::is_root() => {
            let args: Vec<String> = std::env::args().skip(1).collect();
            let code = crate::daemon::client::run(&store::daemon_socket(root), &args, &std::env::current_dir()?)?;
            std::process::exit(code)
        }
        OsCommand::StartOnce { version } => {
            super::system::boot_menu::start_once(root, version)?;
            println!("{}", crate::style::out().line(&format!("✓ Version {version} starts at the next start, once · the newest starts the time after")));
            Ok(())
        }
        OsCommand::BootMenu => {
            ensure!(profile::is_root(), "this runs as root, as the computer starts");
            // Never fails the service: the menu starts its versions anyway.
            println!("{}", super::system::boot_menu::at_start(root));
            Ok(())
        }
        OsCommand::BootFinished { arm } => {
            ensure!(profile::is_root(), "this runs as root, as the computer starts");
            // Never holds up the start.
            if arm {
                println!("{}", super::boot_finished::arm(root));
                Ok(())
            } else {
                super::boot_finished::run(root)
            }
        }
        OsCommand::LoginCheck => {
            ensure!(profile::is_root(), "this runs as root, as the computer starts");
            super::login_check::run(root)
        }
        OsCommand::BootMessage => {
            ensure!(profile::is_root(), "this runs as root, as the computer starts");
            super::login_check::boot_message(root)
        }
        OsCommand::OsUsers { system } => super::cmd::os_users(root, system),
        OsCommand::OsOwnFiles => {
            ensure!(!profile::is_root(), "nami os-own-files runs as a person, not root");
            super::cmd::own_files(root)
        }
        // Runs as the caller; missing paths come into the store through the daemon.
        OsCommand::Usb { list: true, json, .. } => super::list_sticks(json),
        OsCommand::Usb { config, to, out, yes, system_only, json, password_stdin, for_anyone, .. } => super::cmd::usb(root, config, to, out, yes, system_only, json, password_stdin, for_anyone, false, None),
        OsCommand::Iso { config, out, json, password_stdin, arch } => super::cmd::usb(root, Some(config), None, Some(out), true, None, json, password_stdin, false, true, arch),
        OsCommand::UsbWrite { image, device, yes, json } => super::cmd::usb_write(image, device, yes, json),
        OsCommand::InstallTo { list: true, .. } => super::install_list(),
        OsCommand::InstallTo { disk, yes, encrypt, next_to_windows, whole_disk, size, json, password_stdin, person_stdin, seed, .. } => super::cmd::install_to(disk, yes, encrypt, next_to_windows, whole_disk, size, json, password_stdin, super::FirstStart { person: person_stdin, seed }),
        OsCommand::OsChecks { file } => super::print_checks(&file),
        OsCommand::OsPaths { file } => super::cmd::os_paths(root, file),
        OsCommand::FirstPerson => first_person(root),
        OsCommand::NewPassword if !profile::is_root() => as_root(root),
        OsCommand::NewPassword => super::people::new_password(root),
    }
}

/// This command through the daemon, with the answers on stdin.
fn as_root(root: &Path) -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut input = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
    let code = crate::daemon::client::run_with(&store::daemon_socket(root), &args, &std::env::current_dir()?, Some(input))?;
    std::process::exit(code);
}

fn first_person(root: &Path) -> Result<()> {
    if !profile::is_root() {
        return as_root(root);
    }
    let store = Store::open(root)?;
    let profiles = Profiles::for_current_user(&store)?;
    super::cmd::first_person(root, &store, &profiles)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_login_screen_sets_up_the_first_person() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(daemon_allows(&args(&["first-person"]), 977, "greeter").unwrap().is_ok());
        assert!(daemon_allows(&args(&["first-person"]), 0, "root").unwrap().is_ok());
        let no = daemon_allows(&args(&["first-person"]), 1000, "ada").unwrap().unwrap_err().to_string();
        assert!(no.contains("only the login screen"), "{no}");
        assert!(daemon_allows(&args(&["new-password"]), 977, "greeter").unwrap().is_ok());
        assert!(daemon_allows(&args(&["new-password"]), 1000, "ada").unwrap().is_err());
        assert!(daemon_allows(&args(&["first-person", "--json"]), 977, "greeter").unwrap().is_err());
        assert!(daemon_allows(&args(&["install", "firefox"]), 1000, "ada").is_none());
        assert!(!crate::daemon::ADMIN_COMMANDS.contains(&FIRST_PERSON) && !crate::daemon::ADMIN_COMMANDS.contains(&NEW_PASSWORD));
    }

    /// Units, activation, nami-gui and nami call these by name and arguments.
    #[test]
    fn its_command_line_is_as_it_was() {
        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../namios/src/cli.golden.json");
        crate::cli::same_as_kept(&file, <OsCommand as Subcommand>::has_subcommand);
    }
}
