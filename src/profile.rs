use std::env;
use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::dirs;

/// Command-line tools worth knowing about when answering. The model is told
/// which of these are installed and which aren't, so it can recommend the
/// better tool and say when it needs installing.
#[rustfmt::skip]
const TOOLS: &[&str] = &[
    // finding and viewing files
    "fd", "rg", "fzf", "plocate", "eza", "lsd", "bat", "tree", "zoxide",
    // disk usage and file management
    "dust", "duf", "ncdu", "gdu", "trash-put", "gio", "rsync", "rclone", "compsize",
    // text and data
    "jq", "yq", "sd", "delta", "glow", "pandoc", "bc",
    // processes and hardware
    "btop", "htop", "btm", "procs", "lsof", "strace", "iotop", "smartctl", "inxi", "fastfetch",
    // network
    "curl", "wget", "aria2c", "xh", "http", "nmap", "dig", "mtr", "iperf3", "nc",
    // archives
    "7z", "unzip", "zip", "zstd", "unrar", "pigz",
    // pacman helpers
    "paccache", "checkupdates", "pactree", "expac", "pkgfile", "reflector", "downgrade",
    // btrfs and snapshots
    "btrfs", "snapper", "timeshift",
    // development
    "git", "gh", "lazygit", "make", "just", "tokei", "hyperfine", "entr", "watchexec", "shellcheck",
    // containers
    "docker", "podman", "distrobox",
    // media
    "ffmpeg", "magick", "yt-dlp", "exiftool",
    // terminal helpers
    "tmux", "zellij", "tldr", "parallel", "pv",
    // clipboard
    "wl-copy", "xclip", "xsel",
    // editors
    "nvim", "vim", "nano", "micro", "hx", "code",
    // privilege
    "sudo", "doas", "run0",
];

#[rustfmt::skip]
const PACKAGE_MANAGERS: &[&str] = &[
    "pacman", "paru", "yay", "pikaur", "flatpak", "snap", "nix", "apt", "dnf", "zypper", "brew",
    "cargo", "pipx", "uv", "npm",
];

const PACMAN_DB: &str = "/var/lib/pacman/local";
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    fishmate: String,
    os: Option<String>,
    kernel: Option<String>,
    arch: String,
    fish: Option<String>,
    desktop: Option<String>,
    init: Option<String>,
    root_fs: Option<String>,
    editor: Option<String>,
    package_managers: Vec<String>,
    installed: Vec<String>,
    missing: Vec<String>,
}

pub fn cache_path() -> PathBuf {
    dirs::cache().join("profile.json")
}

/// The cached profile, rebuilt first if it is missing or stale.
pub fn load() -> Profile {
    let path = cache_path();
    if let Some(profile) = read_cache(&path) {
        return profile;
    }
    let profile = collect();
    // A cache that can't be written only means collecting again next time.
    let _ = write_cache(&path, &profile);
    profile
}

fn read_cache(path: &Path) -> Option<Profile> {
    let written = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    if is_stale(written) {
        return None;
    }
    let profile: Profile = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (profile.fishmate == env!("CARGO_PKG_VERSION")).then_some(profile)
}

/// Installing or removing a package touches pacman's database, and installs
/// outside pacman (cargo, flatpak, a script in ~/.local/bin) touch a directory
/// on PATH, so either being newer than the cache means it may be out of date.
fn is_stale(written: SystemTime) -> bool {
    if written.elapsed().map_or(true, |age| age > MAX_AGE) {
        return true;
    }
    let newer = |dir: &Path| {
        fs::metadata(dir)
            .and_then(|m| m.modified())
            .is_ok_and(|modified| modified > written)
    };
    newer(Path::new(PACMAN_DB)) || path_dirs().iter().any(|dir| newer(dir))
}

fn write_cache(path: &Path, profile: &Profile) -> Result<()> {
    let dir = path.parent().context("cache path has no parent")?;
    fs::create_dir_all(dir)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(profile)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn collect() -> Profile {
    let dirs = path_dirs();
    let (package_managers, _) = split_by_presence(PACKAGE_MANAGERS, &dirs);
    let (installed, missing) = split_by_presence(TOOLS, &dirs);

    Profile {
        fishmate: env!("CARGO_PKG_VERSION").to_string(),
        os: fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|t| os_name(&t)),
        kernel: read_trimmed("/proc/sys/kernel/osrelease"),
        arch: env::consts::ARCH.to_string(),
        fish: fish_version(),
        desktop: desktop(),
        init: Path::new("/run/systemd/system")
            .is_dir()
            .then(|| "systemd".to_string()),
        root_fs: fs::read_to_string("/proc/mounts")
            .ok()
            .and_then(|t| root_fs(&t)),
        editor: non_empty_var("VISUAL").or_else(|| non_empty_var("EDITOR")),
        package_managers,
        installed,
        missing,
    }
}

impl Profile {
    /// The profile as the model sees it: one fact per line, always in the same
    /// order, so the text stays byte-identical and the prompt cache keeps hitting.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let mut line = |label: &str, value: Option<&str>| {
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                let _ = writeln!(out, "{label}: {value}");
            }
        };
        line("os", self.os.as_deref());
        let kernel = self.kernel.as_ref().map(|k| format!("{k} ({})", self.arch));
        line("kernel", kernel.as_deref());
        let shell = Some(match &self.fish {
            Some(version) => format!("fish {version}"),
            None => "fish (version unknown)".to_string(),
        });
        line("shell", shell.as_deref());
        line("desktop", self.desktop.as_deref());
        line("init system", self.init.as_deref());
        line("root filesystem", self.root_fs.as_deref());
        line("editor", self.editor.as_deref());
        line("package managers", Some(&self.package_managers.join(", ")));
        line("installed tools", Some(&self.installed.join(", ")));
        line("not installed", Some(&self.missing.join(", ")));
        out
    }
}

/// Splits `names` into (installed, not installed), each sorted.
fn split_by_presence(names: &[&str], dirs: &[PathBuf]) -> (Vec<String>, Vec<String>) {
    let (mut installed, mut missing): (Vec<String>, Vec<String>) = names
        .iter()
        .map(|name| name.to_string())
        .partition(|name| dirs.iter().any(|dir| is_executable(&dir.join(name))));
    installed.sort();
    missing.sort();
    (installed, missing)
}

fn path_dirs() -> Vec<PathBuf> {
    env::var_os("PATH")
        .map(|path| {
            env::split_paths(&path)
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default()
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn os_name(os_release: &str) -> Option<String> {
    let field = |key: &str| {
        os_release
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .map(|value| value.trim().trim_matches('"').to_string())
            .filter(|value| !value.is_empty())
    };
    let mut name = field("NAME")?;
    if let Some(version) = field("VERSION_ID").or_else(|| field("BUILD_ID")) {
        let _ = write!(name, " ({version})");
    }
    if let Some(like) = field("ID_LIKE") {
        let _ = write!(name, ", based on {like}");
    }
    Some(name)
}

fn fish_version() -> Option<String> {
    let output = Command::new("fish").arg("--version").output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    // "fish, version 4.9.3"
    Some(text.trim().rsplit(' ').next()?.to_string())
}

fn desktop() -> Option<String> {
    let desktop = non_empty_var("XDG_CURRENT_DESKTOP")?.replace(':', ", ");
    Some(match non_empty_var("XDG_SESSION_TYPE") {
        Some(session) => format!("{desktop} on {session}"),
        None => desktop,
    })
}

fn root_fs(mounts: &str) -> Option<String> {
    // The last entry for / wins: later mounts sit on top of earlier ones.
    mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            (fields.next()? == "/").then(|| fields.next().map(str::to_string))?
        })
        .last()
}

fn read_trimmed(path: &str) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_string())
}

fn non_empty_var(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_name_from_os_release() {
        let cachyos = "NAME=\"CachyOS Linux\"\nPRETTY_NAME=\"CachyOS\"\nID=cachyos\nID_LIKE=arch\nBUILD_ID=rolling\n";
        assert_eq!(
            os_name(cachyos).unwrap(),
            "CachyOS Linux (rolling), based on arch"
        );
        let ubuntu = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nID_LIKE=debian\n";
        assert_eq!(os_name(ubuntu).unwrap(), "Ubuntu (24.04), based on debian");
        assert_eq!(os_name("ID=arch\n"), None);
    }

    #[test]
    fn root_fs_takes_the_last_mount_on_root() {
        let mounts = "proc /proc proc rw 0 0\n\
                      /dev/nvme0n1p2 / ext4 rw 0 0\n\
                      /dev/nvme0n1p2 /home btrfs rw 0 0\n\
                      /dev/mapper/root / btrfs rw 0 0\n";
        assert_eq!(root_fs(mounts).unwrap(), "btrfs");
        assert_eq!(root_fs("proc /proc proc rw 0 0\n"), None);
    }

    #[test]
    fn only_executable_files_count_as_installed() {
        let dir = env::temp_dir().join(format!("fishmate-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("subdir")).unwrap();
        fs::write(dir.join("runs"), "").unwrap();
        fs::set_permissions(dir.join("runs"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(dir.join("plain"), "").unwrap();
        fs::set_permissions(dir.join("plain"), fs::Permissions::from_mode(0o644)).unwrap();

        let (installed, missing) =
            split_by_presence(&["subdir", "runs", "plain", "absent"], &[dir.clone()]);
        fs::remove_dir_all(&dir).unwrap();

        assert_eq!(installed, ["runs"]);
        assert_eq!(missing, ["absent", "plain", "subdir"]);
    }
}
