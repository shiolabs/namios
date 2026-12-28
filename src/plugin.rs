//! namiOS's side of src/nami_os.rs.

use std::path::Path;

use anyhow::Result;

use crate::config::Config;
use crate::nami_os::NamiOs;
use crate::profile::Profiles;
use crate::query::Step;
use crate::store::Store;

use super::system;

pub struct Impl;

pub static NAMI_OS: Impl = Impl;

impl NamiOs for Impl {
    fn commands(&self, cmd: clap::Command) -> clap::Command {
        <super::cli::OsCommand as clap::Subcommand>::augment_subcommands(cmd)
    }

    fn owns(&self, name: &str) -> bool {
        <super::cli::OsCommand as clap::Subcommand>::has_subcommand(name)
    }

    fn run(&self, root: &Path, m: &clap::ArgMatches) -> Result<()> {
        super::cli::run(root, m)
    }

    fn help_group(&self) -> &'static [&'static str] {
        super::cli::HELP_GROUP
    }

    fn examples(&self) -> &'static [(&'static str, &'static [(&'static str, &'static str)])] {
        super::cli::EXAMPLES
    }

    fn daemon_allows(&self, args: &[String], uid: u32, name: &str) -> Option<Result<()>> {
        super::cli::daemon_allows(args, uid, name)
    }

    fn switch(&self, store: &Store, file: &Path, config: &Config, dry_run: bool) -> Result<()> {
        super::switch(store, file, config, dry_run, super::When::Now)
    }

    fn go_live(&self, root: &Path) -> Result<()> {
        super::go_live(root)
    }

    fn daily_update(&self, store: &Store) -> Result<()> {
        super::cmd::os_update(store)
    }

    fn system_file_changed(&self, before: &str, after: &str) {
        super::follow_timezone(before, after);
    }

    fn system_file_corrected(&self, root: &Path, before: &str, after: &str) {
        super::made_from_corrected(root, before, after);
    }

    fn started_from_stick(&self) -> bool {
        super::from_stick()
    }

    fn history(&self, root: &Path) -> Result<Vec<Step>> {
        super::history::history(root)
    }

    fn diff(&self, from: Option<u64>, to: Option<u64>, raw: bool, json: bool) -> Result<()> {
        super::history::diff(from, to, raw, json)
    }

    fn undo(&self, store: &Store, profiles: &Profiles, generation: Option<u64>) -> Result<()> {
        super::history::undo(store, profiles, generation)
    }

    fn current_system(&self, root: &Path) -> Option<(String, Vec<String>)> {
        let system = root.join("run/current-system");
        let flat = system::read_flat(&system).ok()?;
        Some((flat, system::roots_of(&system)))
    }

    fn roots(&self, root: &Path, except: &[u64]) -> Vec<String> {
        let dir = system::os_dir(root);
        system::generations(root).into_iter().filter(|g| !except.contains(g)).flat_map(|g| system::roots_of(&dir.join(format!("system-{g}")))).collect()
    }

    fn pick(&self, root: &Path, policy: &crate::profile::Prune) -> Vec<u64> {
        super::pick_systems(root, policy)
    }

    fn remove(&self, root: &Path, systems: &[u64]) -> Vec<u64> {
        let gone = systems.iter().copied().filter(|g| super::remove_system(root, *g).is_ok()).collect();
        super::remove_stray_boot_files(root);
        gone
    }

    fn clean_up(&self, root: &Path, policy: &crate::cleanup::Policy, now: u64, low: bool) -> Vec<u64> {
        super::clean_up_systems(root, policy, now, low)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `nami gc` keeps what namiOS's systems use; only what `nami gc --dry-run` counts as gone is left out.
    #[test]
    fn the_stores_cleanup_keeps_the_systems() {
        assert!(crate::nami_os::plugin().is_some());
        let root = std::env::temp_dir().join(format!("nami-os-roots-{}", std::process::id()));
        let os = system::os_dir(&root);
        let path = |g: u64| format!("/nix/store/0000000000000000000000000000000{g}-bash-5.{g}");
        for g in [1, 2] {
            std::fs::create_dir_all(os.join(format!("system-{g}"))).unwrap();
            std::fs::write(os.join(format!("system-{g}/packages")), format!("{}\n", path(g))).unwrap();
        }
        let store = Store::open_direct(&root, false).unwrap();
        let all = crate::profile::all_roots(&store).unwrap();
        let without_1 = crate::profile::all_roots_without(&store, &[], &[1]).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(all.contains(&path(1)) && all.contains(&path(2)), "{all:?}");
        assert!(!without_1.contains(&path(1)) && without_1.contains(&path(2)), "{without_1:?}");
    }
}
