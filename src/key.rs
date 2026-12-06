use std::env;
use std::io::{self, BufRead, IsTerminal};

use anyhow::{Context, Result, bail};

const SERVICE: &str = "fishmate";
const ACCOUNT: &str = "anthropic-api-key";
const ENV_VAR: &str = "ANTHROPIC_API_KEY";

/// The API key: `ANTHROPIC_API_KEY` if it is set, otherwise the one in the keyring.
pub fn get() -> Result<Option<String>> {
    if let Some(key) = from_env() {
        return Ok(Some(key));
    }
    match entry()?.get_password() {
        Ok(key) => Ok(Some(key)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(err) => Err(err).context("can't read the API key from the keyring"),
    }
}

pub fn set() -> Result<()> {
    let input = if io::stdin().is_terminal() {
        rpassword::prompt_password("Anthropic API key (input is hidden): ")?
    } else {
        // Lets a password manager pipe the key in: pass show anthropic | fishmate key set
        let mut line = String::new();
        io::stdin().lock().read_line(&mut line)?;
        line
    };
    let key = input.trim();
    if key.is_empty() {
        bail!("no key entered, nothing stored");
    }
    if key.chars().any(char::is_whitespace) {
        bail!("the key contains spaces or line breaks, nothing stored");
    }
    if !key.starts_with("sk-ant-") {
        eprintln!("Warning: Anthropic API keys usually start with sk-ant-. Storing it anyway.");
    }
    entry()?
        .set_password(key)
        .context("can't store the key in the keyring")?;
    println!("Stored the API key in the system keyring.");
    warn_if_env_overrides();
    Ok(())
}

pub fn remove() -> Result<()> {
    match entry()?.delete_credential() {
        Ok(()) => println!("Removed the API key from the system keyring."),
        Err(keyring::Error::NoEntry) => println!("There was no API key in the system keyring."),
        Err(err) => return Err(err).context("can't remove the key from the keyring"),
    }
    warn_if_env_overrides();
    Ok(())
}

fn from_env() -> Option<String> {
    let key = env::var(ENV_VAR).ok()?;
    let key = key.trim();
    (!key.is_empty()).then(|| key.to_string())
}

fn warn_if_env_overrides() {
    if from_env().is_some() {
        println!("Note: {ENV_VAR} is set in this shell, and it wins over the keyring.");
    }
}

fn entry() -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, ACCOUNT).context(
        "can't open the system keyring; fishmate needs a Secret Service provider \
         such as KDE Wallet or GNOME Keyring, or set ANTHROPIC_API_KEY instead",
    )
}
