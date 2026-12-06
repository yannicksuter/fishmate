//! The terminal, for when fishmate draws there directly instead of on stdout.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Write};

use anyhow::{Context, Result};
use crossterm::terminal;

/// /dev/tty for writing. Raw mode turns off output processing, so every
/// `\n` is written as `\r\n`.
pub fn writer() -> Result<CrLf<BufWriter<File>>> {
    let tty = OpenOptions::new()
        .write(true)
        .open("/dev/tty")
        .context("can't open the terminal")?;
    Ok(CrLf(BufWriter::new(tty)))
}

pub struct CrLf<W>(W);

impl<W: Write> Write for CrLf<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        for (i, chunk) in buf.split(|&b| b == b'\n').enumerate() {
            if i > 0 {
                self.0.write_all(b"\r\n")?;
            }
            self.0.write_all(chunk)?;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Raw mode for as long as this lives. Keys arrive one at a time, unechoed,
/// and Ctrl+C is a key instead of a signal.
pub struct RawMode(());

impl RawMode {
    pub fn enable() -> Result<RawMode> {
        terminal::enable_raw_mode().context("can't switch the terminal to raw mode")?;
        Ok(RawMode(()))
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_feeds_get_a_carriage_return() {
        let mut out = CrLf(Vec::new());
        write!(out, "one\ntwo\n\nthree").unwrap();
        assert_eq!(out.0, b"one\r\ntwo\r\n\r\nthree");
    }
}
