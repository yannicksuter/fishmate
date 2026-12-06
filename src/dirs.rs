use std::env;
use std::path::PathBuf;

pub fn config() -> PathBuf {
    base("XDG_CONFIG_HOME", ".config").join("fishmate")
}

pub fn cache() -> PathBuf {
    base("XDG_CACHE_HOME", ".cache").join("fishmate")
}

pub fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn base(var: &str, fallback: &str) -> PathBuf {
    // The XDG spec says relative paths in these variables are invalid and must be ignored.
    match env::var_os(var).map(PathBuf::from) {
        Some(dir) if dir.is_absolute() => dir,
        _ => home().join(fallback),
    }
}
