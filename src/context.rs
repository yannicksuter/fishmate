use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use crate::dirs;

/// What changes from one question to the next. Kept out of the machine
/// profile so the cached prompt prefix stays the same between questions.
pub struct Context {
    pub directory: String,
    pub terminal: Option<String>,
    pub last_command: Option<String>,
    pub last_status: Option<i32>,
}

impl Context {
    pub fn gather(last_command: Option<String>, last_status: Option<i32>) -> Context {
        Context {
            directory: directory(),
            terminal: terminal(),
            last_command: last_command.filter(|c| !c.trim().is_empty()),
            last_status,
        }
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "directory: {}", self.directory);
        if let Some(terminal) = &self.terminal {
            let _ = writeln!(out, "terminal: {terminal}");
        }
        match (&self.last_command, self.last_status) {
            (Some(command), Some(status)) => {
                let _ = writeln!(out, "last command: {command}\nits exit status: {status}");
            }
            (Some(command), None) => {
                let _ = writeln!(out, "last command: {command}");
            }
            _ => {}
        }
        out
    }
}

fn directory() -> String {
    // $PWD keeps the path the user typed (through symlinks); fall back to the
    // real path if it's missing or stale.
    let real = env::current_dir().unwrap_or_default();
    let dir = env::var_os("PWD")
        .map(PathBuf::from)
        .filter(|pwd| {
            pwd.is_absolute() && fs::canonicalize(pwd).ok() == fs::canonicalize(&real).ok()
        })
        .unwrap_or(real);
    let home = dirs::home();
    match dir.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => {
            if rest.as_os_str().is_empty() {
                "~".to_string()
            } else {
                format!("~/{}", rest.display())
            }
        }
        _ => dir.display().to_string(),
    }
}

fn terminal() -> Option<String> {
    let var = |name: &str| env::var(name).ok().filter(|v| !v.is_empty());
    let name = if var("KONSOLE_VERSION").is_some() {
        "Konsole".to_string()
    } else if var("KITTY_WINDOW_ID").is_some() {
        "kitty".to_string()
    } else if var("ALACRITTY_WINDOW_ID").is_some() {
        "Alacritty".to_string()
    } else if var("WEZTERM_PANE").is_some() {
        "WezTerm".to_string()
    } else if var("GHOSTTY_RESOURCES_DIR").is_some() {
        "Ghostty".to_string()
    } else if let Some(program) = var("TERM_PROGRAM").filter(|p| p != "tmux") {
        match program.as_str() {
            "vscode" => "VS Code's integrated terminal".to_string(),
            _ => program,
        }
    } else if var("VTE_VERSION").is_some() {
        "a VTE-based terminal (GNOME Terminal, Tilix, ...)".to_string()
    } else {
        var("TERM")?
    };
    let multiplexer = if var("TMUX").is_some() {
        " inside tmux"
    } else if var("ZELLIJ").is_some() {
        " inside zellij"
    } else {
        ""
    };
    Some(format!("{name}{multiplexer}"))
}
