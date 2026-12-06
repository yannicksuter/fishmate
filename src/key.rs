use std::env;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, IsTerminal, Write};

use anyhow::{Context, Result, bail};
use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind, KeyModifiers,
};
use crossterm::{execute, terminal};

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
        read_masked("Anthropic API key: ")?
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

/// Long enough to see that something arrived, short enough not to wrap.
const MAX_STARS: usize = 32;

/// Reads the key on the terminal, showing stars and a character count
/// instead of the key, so a paste visibly lands.
fn read_masked(prompt: &str) -> Result<String> {
    let mut term = RawTerminal::open()?;
    let mut input = String::new();
    loop {
        let count = input.chars().count();
        let stars = "*".repeat(count.min(MAX_STARS));
        let note = match count {
            0 => String::new(),
            1 => " (1 character)".to_string(),
            n => format!(" ({n} characters)"),
        };
        write!(term.tty, "\r\x1b[2K{prompt}{stars}{note}")?;
        term.tty.flush()?;

        match event::read()? {
            Event::Paste(text) => input.push_str(&text),
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
                match key.code {
                    KeyCode::Enter => break,
                    KeyCode::Esc => bail!("cancelled, nothing stored"),
                    KeyCode::Char('c' | 'd') if ctrl => bail!("cancelled, nothing stored"),
                    KeyCode::Char('u') if ctrl => input.clear(),
                    KeyCode::Backspace => {
                        input.pop();
                    }
                    KeyCode::Char(c) if !ctrl => input.push(c),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    Ok(input)
}

/// Raw mode and bracketed paste for as long as it lives; both are switched
/// off again on drop, including when reading fails or is cancelled.
struct RawTerminal {
    tty: File,
}

impl RawTerminal {
    fn open() -> Result<RawTerminal> {
        let tty = OpenOptions::new()
            .write(true)
            .open("/dev/tty")
            .context("can't open the terminal")?;
        terminal::enable_raw_mode().context("can't switch the terminal to raw mode")?;
        let mut term = RawTerminal { tty };
        // With bracketed paste a paste arrives as one event, line breaks included.
        execute!(term.tty, EnableBracketedPaste)?;
        Ok(term)
    }
}

impl Drop for RawTerminal {
    fn drop(&mut self) {
        let _ = execute!(self.tty, DisableBracketedPaste);
        let _ = write!(self.tty, "\r\n");
        let _ = terminal::disable_raw_mode();
    }
}

fn entry() -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, ACCOUNT).context(
        "can't open the system keyring; fishmate needs a Secret Service provider \
         such as KDE Wallet or GNOME Keyring, or set ANTHROPIC_API_KEY instead",
    )
}
