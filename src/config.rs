use std::fs;
use std::io;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::dirs;

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub model: String,
    pub effort: Effort,
    pub accent: Rgb,
    pub trigger: char,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            model: "claude-opus-5-5".to_string(),
            effort: Effort::Medium,
            accent: Rgb(0xa7, 0x8b, 0xfa),
            trigger: '#',
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub fn as_str(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub struct Rgb(pub u8, pub u8, pub u8);

impl TryFrom<String> for Rgb {
    type Error = String;

    fn try_from(value: String) -> Result<Self, String> {
        let hex = value.strip_prefix('#').unwrap_or(&value);
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!(
                "expected a hex color like \"#a78bfa\", got {value:?}"
            ));
        }
        let channel = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
        Ok(Rgb(channel(0), channel(2), channel(4)))
    }
}

pub fn path() -> PathBuf {
    dirs::config().join("config.toml")
}

/// Reads the config file. A missing file is fine: every setting has a default.
pub fn load() -> Result<Config> {
    let path = path();
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Config::default()),
        Err(err) => return Err(err).with_context(|| format!("can't read {}", path.display())),
    };
    parse(&text).with_context(|| format!("problem in {}", path.display()))
}

fn parse(text: &str) -> Result<Config> {
    let config: Config = toml::from_str(text)?;
    if config.model.trim().is_empty() {
        bail!("model can't be empty");
    }
    if config.trigger.is_whitespace() {
        bail!("trigger must be a visible character, like \"#\"");
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_file_gives_defaults() {
        let config = parse("").unwrap();
        assert_eq!(config.model, "claude-opus-5-5");
        assert_eq!(config.effort, Effort::Medium);
        assert_eq!(config.trigger, '#');
    }

    #[test]
    fn reads_every_setting() {
        let config = parse(
            r##"
            model = "claude-haiku-5-5"
            effort = "low"
            accent = "#ff8800"
            trigger = "?"
            "##,
        )
        .unwrap();
        assert_eq!(config.model, "claude-haiku-5-5");
        assert_eq!(config.effort, Effort::Low);
        assert_eq!(config.accent, Rgb(0xff, 0x88, 0x00));
        assert_eq!(config.trigger, '?');
    }

    #[test]
    fn rejects_typos_and_bad_values() {
        assert!(parse("modle = \"x\"").is_err());
        assert!(parse("effort = \"extreme\"").is_err());
        assert!(parse("accent = \"purple\"").is_err());
        assert!(parse("trigger = \"##\"").is_err());
        assert!(parse("trigger = \" \"").is_err());
    }
}
