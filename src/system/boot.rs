//! `init` (what the initrd starts) and `activate` (makes a system the one in use).

use super::*;

/// /run/wrappers/bin is flat: two different programs with one name are refused, so
/// neither replaces the other.
fn one_of_each(wrappers: Vec<String>) -> Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for w in wrappers {
        let name = |w: &str| w.rsplit('/').next().unwrap_or("").to_string();
        match out.iter().find(|o| name(o) == name(&w)) {
            Some(o) if *o == w => {}
            Some(o) => bail!("os.wrappers: two programs named {}: {o} and {w} (/run/wrappers/bin has one of each name)", name(&w)),
            None => out.push(w),
        }
    }
    Ok(out)
}

/// `attr` like `sudo`, `syncthing@2.1` or `./packages/mytool`.
fn owns(attr: &str, owner: &str) -> bool {
    crate::index::split_version(attr).0 == owner || (attr.contains('/') && attr.trim_end_matches('/').rsplit('/').next() == Some(owner))
}

impl Writer<'_> {
    /// `<package>:<path>` only in that package (none makes another's program setuid);
    /// a plain path, in any.
    fn wrapper_path(&self, rel: &str) -> Result<String> {
        let (owner, rel) = crate::config::wrapper_owner(rel);
        let found = match owner {
            Some(owner) => {
                let mut theirs = self.pkgs.iter().filter(|(a, _)| owns(a, owner)).flat_map(|(_, p)| p.iter()).peekable();
                ensure!(theirs.peek().is_some(), "setuid: {owner}:{rel}: {owner} isn't one of the computer's packages");
                theirs.find(|p| self.phys(&format!("{p}/{rel}")).exists()).ok_or_else(|| anyhow!("setuid: {rel}: {owner} doesn't have it (a package makes only its own programs setuid)"))?
            }
            None => self.all().find(|p| self.phys(&format!("{p}/{rel}")).exists()).ok_or_else(|| anyhow!("os.wrappers: {rel}: no package has it"))?,
        };
        Ok(format!("{found}/{rel}"))
    }

    /// Runs at boot and after `nami apply`.
    pub(super) fn scripts(&self, spec: &Spec) -> Result<()> {
        let bash = self.pkg("bash")?;
        let systemd = self.pkg("systemd")?;
        let path = ["coreutils", "findutils", "gnugrep", "gnused", "util-linux.bin"].iter().map(|p| self.pkg(p).map(|s| format!("{s}/bin"))).collect::<Result<Vec<_>>>()?.join(":");
        let sys = &self.sys;
        // Setuid programs, and ones desktop services expect in /run/wrappers (os.wrappers).
        let mut wrappers = Vec::new();
        for w in &spec.wrappers {
            let (mode, rel) = w.split_once(' ').ok_or_else(|| anyhow!("os.wrappers: {w}: \"MODE path\", like \"4755 bin/sudo\""))?;
            ensure!(mode.len() == 4 && u32::from_str_radix(mode, 8).is_ok(), "os.wrappers: {w}: the mode is 4 octal digits, like 4755");
            match self.wrapper_path(rel) {
                Ok(p) => wrappers.push(format!("{mode} {p}")),
                // FUSE 2's fusermount (other-linuxes-desktop): ARM's catalog has no history to
                // find that version in.
                Err(e) if crate::cross::arm() && !rel.contains(':') => eprintln!("leaving out {e}"),
                Err(e) => return Err(e),
            }
        }
        let mut wrappers = one_of_each(wrappers)?;
        // nixpkgs starts some programs (gnome-keyring's D-Bus services, autostart) from
        // /run/wrappers: a plain copy there for those that aren't setuid.
        for name in self.run_wrappers_wanted() {
            if wrappers.iter().any(|w| w.rsplit('/').next() == Some(name.as_str())) {
                continue;
            }
            if let Some(p) = self.all().find(|p| self.phys(&format!("{p}/bin/{name}")).exists()) {
                wrappers.push(format!("0755 {p}/bin/{name}"));
            }
        }
        self.put("wrappers", 0o444, wrappers.join("\n") + "\n")?;
        self.put("init", 0o555, format!(r#"#!{bash}/bin/bash
# Started by the initrd, with the root file system mounted: set up /run,
# make this system the current one, and start systemd.
export PATH={path}
mount -t tmpfs -o mode=755,nosuid,nodev,size=25% tmpfs /run
# Programs that need to be root (sudo, ...) run from here: not nosuid.
mkdir -p /run/wrappers
mount -t tmpfs -o mode=755,nodev,size=64M tmpfs /run/wrappers
ln -sfn {sys} /run/booted-system
{sys}/activate
exec {sys}/systemd/lib/systemd/systemd
"#))?;
        // Foreign binaries ask for their loader here: nix-ld, or else the system's own
        // (which finds only glibc).
        let loader = self.nix_ld().or_else(|| self.glibc_loader());
        let at = crate::cross::loader();
        let mut loader = loader.map(|l| format!("mkdir -p {}\nswap {l} {at}\n", at.rsplit_once('/').map_or("/", |(d, _)| d))).unwrap_or_default();
        // Their scripts' `#!/bin/bash`; the image has /bin/sh and /usr/bin/env.
        loader += &format!("[ -e /bin/bash ] || {{ mkdir -p /bin && ln -sfn {SW}/bin/bash /bin/bash; }}\n");
        self.put("activate", 0o555, format!(r#"#!{bash}/bin/bash
# Make {sys} the system in use: /run/current-system, the setuid
# wrappers, and /etc. A file in /etc that someone changed (or made) stays.
export PATH={path}
system={sys}
swap() {{ ln -sfn "$1" "$2.nami-new" && mv -Tf "$2.nami-new" "$2"; }}
swap $system /run/current-system
{loader}if [ -e $system/opengl-driver ]; then swap "$(readlink -f $system/opengl-driver)" /run/opengl-driver; fi
if [ -e $system/opengl-driver-32 ]; then swap "$(readlink -f $system/opengl-driver-32)" /run/opengl-driver-32; else rm -f /run/opengl-driver-32; fi

new=/run/wrappers/wrappers.$$
mkdir -p $new
while read -r mode p; do
  [ -e "$p" ] || continue
  cp "$p" $new/ && chown 0:0 "$new/${{p##*/}}" && chmod "$mode" "$new/${{p##*/}}"
done < $system/wrappers
old=$(readlink /run/wrappers/bin)
swap $new /run/wrappers/bin
[ -n "$old" ] && [ "$old" != "$new" ] && rm -rf "$old"

# Files and the file chooser don't show /nix (a /.hidden someone has stays as it is).
[ -e /.hidden ] || [ -L /.hidden ] || {{ printf 'nix\n' > /.hidden && chmod 644 /.hidden; }}

mkdir -p /etc
swap $system/etc /etc/static
# The links in /etc now, and where each points: one find, not a readlink for each of the system's
# few thousand files (that was ten seconds of every start, before systemd).
# (Through a file in /run: as the computer starts there's no /dev/fd yet, for bash's <(...).)
declare -A at=()
links=/run/nami-etc-links.$$
find /etc -xdev -type l -printf '%P\0%l\0' > $links
while IFS= read -r -d '' l && IFS= read -r -d '' to; do at[$l]=$to; done < $links
rm -f $links
# The ones not there yet (all of them, at a computer's first start) are listed, and made a
# folder at a time below, not two programs for each file (that was most of the first start).
missing=/run/nami-etc-missing.$$
(cd /etc/static && find . -mindepth 1 \( -type f -o -type l \) -printf '%P\n') | while IFS= read -r f; do
  t=/etc/$f
  if [ -e "$t" ] || [ -L "$t" ]; then
    to=${{at[$f]-}}
    # (A link find didn't list, under a folder that's a link: read as it is.)
    [ -n "$to" ] || [ ! -L "$t" ] || to=$(readlink "$t")
    case $to in /etc/static/*) ;; *) continue;; esac
    [ "$to" = "/etc/static/$f" ] && continue
    # (Into another of the system's files: swapped for this one, as it's there.)
    mkdir -p "${{t%/*}}"
    swap "/etc/static/$f" "$t"
    continue
  fi
  printf '%s\0' "$f"
done > $missing
# Each folder's at once: `ln -t` names each link after its file. (A folder that won't take them
# all, as a file in the way of one: each on its own, as before.)
link_all() {{
  [ $# -gt 0 ] || return 0
  [ -d "$dir" ] || mkdir -p "$dir"
  ln -s -t "$dir" "$@" 2>/dev/null && return 0
  for s in "$@"; do mkdir -p "$dir" && swap "$s" "$dir/${{s##*/}}"; done
}}
dir=/etc
batch=()
sort -z $missing > $missing.sorted
while IFS= read -r -d '' f; do
  d=/etc/$f
  d=${{d%/*}}
  if [ "$d" != "$dir" ]; then
    link_all "${{batch[@]}}"
    dir=$d batch=()
  fi
  batch+=("/etc/static/$f")
done < $missing.sorted
link_all "${{batch[@]}}"
rm -f $missing $missing.sorted
# Links to what this system no longer has.
# (One into /run, for a file with a secret, is there once os-secrets has run.)
find /etc -xdev -type l -lname '/etc/static/*' | while IFS= read -r l; do [ -e "$l" ] || [ -L "$(readlink "$l")" ] || rm -f "$l"; done
# Files that must be real files, with their own mode (sudoers, cupsd.conf).
# One changed on this computer (by someone, or by Settings) is kept, with
# the system's version next to it (.nami-dist); one the system no longer
# has goes, unless it was changed. $state remembers what nami put there,
# once it's on the disk (sync): a computer cut off right after has, at
# worst, an empty file, which is no one's change (it's put there again).
state=/var/lib/nami/etc
# (tray's record of them, from a system tray made: nami's now, so what only
# tray put there goes as well; tray's name for it still reaches it.)
if [ ! -e $state ] && [ -d /var/lib/tray/etc ] && [ ! -L /var/lib/tray/etc ]; then
  mkdir -p /var/lib/nami && mv /var/lib/tray/etc $state && ln -s ../nami/etc /var/lib/tray/etc
fi
mkdir -p $state
(cd $system/copy && find . -type f -printf '%P\n') | while IFS= read -r f; do
  sum=$(sha256sum < "$system/copy/$f")
  # (There already as the system has it, and as nami last put it: nothing to write, or to wait
  # for the disk over.)
  if [ -f "/etc/$f" ] && [ ! -L "/etc/$f" ] && [ "$(cat "$state/$f" 2>/dev/null)" = "$sum" ] && [ "$(stat -c '%a %u %g' "/etc/$f")" = "$(stat -c %a "$system/copy/$f") 0 0" ] && [ "$(sha256sum < "/etc/$f")" = "$sum" ]; then
    rm -f "/etc/$f.nami-dist"
    continue
  fi
  if [ -e "/etc/$f" ] && [ -e "$state/$f" ] && [ "$(sha256sum < "/etc/$f")" != "$(cat "$state/$f")" ] && {{ [ -s "/etc/$f" ] || [ ! -s "$system/copy/$f" ]; }}; then
    [ "$(sha256sum < "/etc/$f")" = "$sum" ] || install -D -o 0 -g 0 -m "$(stat -c %a "$system/copy/$f")" "$system/copy/$f" "/etc/$f.nami-dist"
    continue
  fi
  install -D -o 0 -g 0 -m "$(stat -c %a "$system/copy/$f")" "$system/copy/$f" "/etc/$f.nami-new" && sync "/etc/$f.nami-new" && mv -f "/etc/$f.nami-new" "/etc/$f"
  rm -f "/etc/$f.nami-dist"
  mkdir -p "$(dirname "$state/$f")" && echo "$sum" > "$state/$f"
done
sync -f /etc
(cd $state && find . -type f -printf '%P\n') | while IFS= read -r f; do
  [ -e "$system/copy/$f" ] && continue
  [ "$(sha256sum < "/etc/$f" 2>/dev/null)" = "$(cat "$state/$f")" ] && rm -f "/etc/$f"
  rm -f "$state/$f"
done
# The people, on the first boot; the computer's own from then on, kept in
# line with the file's people (someone new, admins, groups, who's out).
for f in passwd group shadow; do
  [ -e /etc/$f ] || install -o 0 -g 0 -m "$(stat -c %a $system/users/$f)" $system/users/$f /etc/$f
done
[ -x /nami/bin/nami ] && /nami/bin/nami os-users $system
# The users and groups services need (sysusers.d, from the packages and the
# system's files): the ones missing are added, now and after updates.
{systemd}/bin/systemd-sysusers >/dev/null 2>&1 || true
# Files with secrets in them: opened with the computer's key, into /run
# (memory), each for its owner alone.
[ -x /nami/bin/nami ] && /nami/bin/nami os-secrets $system
while IFS=: read -r name _ uid gid _ home _; do
  if [ "$uid" -ge 1000 ] && [ "$uid" -lt 60000 ] && [ ! -e "$home" ]; then install -d -m 700 -o "$uid" -g "$gid" "$home"; fi
done < /etc/passwd
# Each person starts in the first desktop (the login screen remembers their pick after).
if [ -e $system/default-session ]; then
  mkdir -p /var/lib/AccountsService/users
  while IFS=: read -r name _ uid _; do
    f=/var/lib/AccountsService/users/$name
    if [ "$uid" -ge 1000 ] && [ "$uid" -lt 60000 ] && [ ! -e "$f" ]; then
      printf '[User]\nSession=%s\nSystemAccount=false\n' "$(cat $system/default-session)" > "$f"
    fi
  done < /etc/passwd
fi
[ -s /etc/machine-id ] || echo uninitialized > /etc/machine-id
# The disks: the root the boot entry named, and the boot partition on the
# same disk (a USB drive and a disk nami installed are both labelled root).
# (An encrypted root's boot partition is next to the encrypted one.) Next
# to Windows the kernels have a boot partition of their own (XBOOTLDR) at
# /boot, and the EFI partition, Windows', is /efi.
# (From its ISO, tray.live=: the root is in memory, and no disk is the computer's.)
want=LABEL=root
luks=
live=
for a in $(cat /proc/cmdline); do case $a in tray.root=*) want=${{a#tray.root=}};; tray.luks=*) luks=${{a#tray.luks=}};; tray.live=*) live=1;; esac; done
esp= xbootldr=
if [ -z "$live" ] && dev=$(findfs "${{luks:-$want}}" 2>/dev/null); then
  for p in "$(readlink -f /sys/class/block/${{dev##*/}}/..)"/*/partition; do
    p=/dev/$(basename "${{p%/partition}}")
    case "$(blkid -p -s PART_ENTRY_TYPE -o value "$p" 2>/dev/null)" in
      c12a7328-f81f-11d2-ba4b-00a0c93ec93b) [ -n "$esp" ] || esp=PARTUUID=$(blkid -p -s PART_ENTRY_UUID -o value "$p");;
      bc13c2ff-59e6-4262-a352-b275fd6f7172) xbootldr=PARTUUID=$(blkid -p -s PART_ENTRY_UUID -o value "$p");;
    esac
  done
fi
# Lines of someone's own (another disk) stay: all but those for /, /boot and /efi. (crypttab is
# theirs whole.)
own=
[ -n "$live" ] || own=$(sed -E -e '/^# nami(OS from its ISO| writes the lines for)/d' -e '\#^[[:space:]]*[^\#[:space:]][^[:space:]]*[[:space:]]+/(boot|efi)?/?[[:space:]]#d' /etc/fstab 2>/dev/null)
# (A version from before this writes its own three alone, whenever it's started: without our line at
# the top it's from one of those, and what it dropped comes back.)
kept=/var/lib/nami/fstab
if [ -z "$live" ]; then
  if [ -s $kept ] && ! grep -q '^# nami writes the lines for' /etc/fstab 2>/dev/null; then
    if [ -n "$own" ]; then own+=$'\n'$(grep -vxF -- "$own" $kept); else own=$(cat $kept); fi
  fi
  if [ -n "$own" ]; then printf '%s\n' "$own" > $kept; else rm -f $kept; fi
fi
if [ -n "$live" ]; then
  echo '# namiOS from its ISO: everything is in memory'
else
  echo '# nami writes the lines for /, /boot and /efi. Others are yours, and stay.'
  printf '%s / ext4 rw,noatime,x-systemd.growfs 0 1\n' "$want"
  if [ -n "$xbootldr" ] && [ -n "$esp" ]; then
    mkdir -p /efi
    printf '%s /boot vfat umask=0077,nofail 0 2\n%s /efi vfat umask=0077,nofail 0 2\n' "$xbootldr" "$esp"
  else
    printf '%s /boot vfat umask=0077,nofail 0 2\n' "${{esp:-LABEL=ESP}}"
  fi
  [ -z "$own" ] || printf '%s\n' "$own"
fi > /etc/fstab.nami-new && mv -f /etc/fstab.nami-new /etc/fstab
# The time zone, once (Settings changes it after). `auto`: found by itself, from where it is
# (namios-timezone.service), UTC until then.
tz=$(cat $system/timezone)
if [ "$tz" = auto ]; then
  [ -e /etc/localtime ] || [ -L /etc/localtime ] || {{ mkdir -p /var/lib/namios && : > /var/lib/namios/automatic-timezone; }}
  tz=UTC
fi
[ -e /etc/localtime ] || [ -L /etc/localtime ] || ln -s "/etc/zoneinfo/$tz" /etc/localtime
# All of it on the disk now: the first boot's people and files too.
sync -f /etc
true
"#))?;
        Ok(())
    }
}

#[cfg(test)]
mod wrapper_tests {
    #[test]
    fn two_wrappers_with_one_name_are_refused() {
        let ok = super::one_of_each(vec!["4755 /nix/store/a-sudo/bin/sudo".into(), "4755 /nix/store/a-sudo/bin/sudo".into(), "4755 /nix/store/b-pam/bin/unix_chkpwd".into()]).unwrap();
        assert_eq!(ok.len(), 2);
        let err = super::one_of_each(vec!["4755 /nix/store/a-sudo/bin/sudo".into(), "0755 /nix/store/c-other/bin/sudo".into()]).unwrap_err();
        assert!(format!("{err}").contains("two programs named sudo"), "{err}");
    }

    // A package can only make its own programs setuid; nami's own plain paths may use any package's.
    #[test]
    fn a_package_makes_only_its_own_programs_setuid() {
        use super::super::Writer;
        use crate::store::Store;
        let tmp = std::env::temp_dir().join(format!("nami-wrapper-owner-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let bash = "/nix/store/00000000000000000000000000000000-bash-5.3";
        let tool = "/nix/store/11111111111111111111111111111111-mytool-1.0";
        for (p, f) in [(bash, "bin/bash"), (tool, "bin/mytool")] {
            let file = tmp.join(p.trim_start_matches('/')).join(f);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "x").unwrap();
        }
        let store = Store::open_direct_readonly(&tmp).unwrap();
        let pkgs = vec![("bash".to_string(), vec![bash.to_string()]), ("./packages/mytool".to_string(), vec![tool.to_string()])];
        let w = Writer { store: &store, dir: tmp.join("sys"), sys: "/nami/os/system-1".into(), pkgs, tools: Vec::new(), firmware: Vec::new(), graphics: Vec::new(), graphics_32bit: Vec::new(), modules: Vec::new(), libraries: Vec::new(), restart_on: Default::default() };
        assert_eq!(w.wrapper_path("mytool:bin/mytool").unwrap(), format!("{tool}/bin/mytool"));
        assert_eq!(w.wrapper_path("bash:bin/bash").unwrap(), format!("{bash}/bin/bash"));
        let e = w.wrapper_path("mytool:bin/bash").unwrap_err().to_string();
        assert!(e.contains("mytool doesn't have it"), "{e}");
        let e = w.wrapper_path("evil:bin/bash").unwrap_err().to_string();
        assert!(e.contains("isn't one of the computer's packages"), "{e}");
        // nami's own plain path.
        assert_eq!(w.wrapper_path("bin/bash").unwrap(), format!("{bash}/bin/bash"));
        assert_eq!(crate::config::setuid_wrapper(Some("mytool"), "bin/mytool"), "4755 mytool:bin/mytool");
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
