//! Draws an answer as a framed block, line by line as it streams in.
//!
//! The model writes a small line format (see the system prompt):
//! `$ command`, `! warning`, `part :: explanation`, and plain prose.

use std::io::{self, Write};
use std::sync::LazyLock;

use regex::Regex;

use crate::style::Style;

const MAX_WIDTH: usize = 100;
const MIN_WIDTH: usize = 40;
/// "│  " in front of every line.
const GUTTER: usize = 3;
/// Breakdown parts wider than this get a line of their own.
const MAX_PART: usize = 22;
/// Space between the widest part and its explanation.
const GAP: usize = 4;

pub fn frame_width() -> usize {
    let columns = crossterm::terminal::size().map_or(80, |(cols, _)| usize::from(cols));
    columns.clamp(MIN_WIDTH, MAX_WIDTH)
}

/// Splits streamed text into complete lines.
#[derive(Default)]
pub struct LineBuffer {
    partial: String,
}

impl LineBuffer {
    pub fn push(&mut self, text: &str) -> Vec<String> {
        self.partial.push_str(text);
        let mut lines = Vec::new();
        while let Some(end) = self.partial.find('\n') {
            lines.push(self.partial[..end].to_string());
            self.partial.drain(..=end);
        }
        lines
    }

    pub fn finish(&mut self) -> Option<String> {
        let rest = std::mem::take(&mut self.partial);
        (!rest.is_empty()).then_some(rest)
    }
}

#[derive(Debug, PartialEq)]
enum Line<'a> {
    Blank,
    Fence,
    Command(&'a str),
    Warning(&'a str),
    Row { part: &'a str, text: &'a str },
    Prose(&'a str),
}

fn classify(line: &str) -> Line<'_> {
    let line = line.trim_end();
    if line.trim().is_empty() {
        Line::Blank
    } else if line.trim_start().starts_with("```") {
        Line::Fence
    } else if let Some(command) = line.strip_prefix("$ ") {
        Line::Command(command)
    } else if let Some(warning) = line.strip_prefix("! ") {
        Line::Warning(warning.trim_start())
    } else if let Some((part, text)) = line.split_once(" :: ") {
        Line::Row {
            part: part.trim_end(),
            text: text.trim(),
        }
    } else {
        Line::Prose(line)
    }
}

pub struct Frame<W: Write> {
    out: W,
    style: Style,
    width: usize,
    opened: bool,
    started: bool,
    blank_pending: bool,
    /// A status line (the spinner) is on screen and must go before anything else.
    status_shown: bool,
    rows: Vec<(String, String)>,
}

impl<W: Write> Frame<W> {
    pub fn new(out: W, style: Style, width: usize) -> Self {
        Frame {
            out,
            style,
            width,
            opened: false,
            started: false,
            blank_pending: false,
            status_shown: false,
            rows: Vec::new(),
        }
    }

    pub fn style(&self) -> Style {
        self.style
    }

    pub fn is_open(&self) -> bool {
        self.opened
    }

    /// Shows a one-line status, like the spinner, until the frame opens.
    pub fn status(&mut self, text: &str) -> io::Result<()> {
        if self.opened {
            return Ok(());
        }
        write!(self.out, "\r\x1b[2K{text}")?;
        self.status_shown = true;
        self.out.flush()
    }

    fn clear_status(&mut self) -> io::Result<()> {
        if self.status_shown {
            write!(self.out, "\r\x1b[2K")?;
            self.status_shown = false;
        }
        Ok(())
    }

    /// The frame opens with the first line written, so an error before any
    /// answer leaves nothing half-drawn behind.
    fn open(&mut self) -> io::Result<()> {
        self.clear_status()?;
        self.opened = true;
        let title = "╭─ fishmate ";
        let rule = "─".repeat(self.width.saturating_sub(title.chars().count()));
        writeln!(self.out, "{}", self.style.accent(&format!("{title}{rule}")))?;
        self.out.flush()
    }

    pub fn line(&mut self, raw: &str) -> io::Result<()> {
        let line = classify(raw);
        if let Line::Row { part, text } = line {
            self.rows.push((part.to_string(), text.to_string()));
            return Ok(());
        }
        self.flush_rows()?;
        match line {
            Line::Blank => self.blank_pending = self.started,
            Line::Fence => {}
            Line::Command(command) => {
                let chars = placeholders(command);
                self.write_wrapped(&chars, 2, |s, span, text| match span {
                    Span::Code => s.accent(text),
                    _ => s.bold(text),
                })?;
            }
            Line::Warning(warning) => {
                let mut chars = vec![('!', Span::Bold), (' ', Span::Plain)];
                chars.extend(inline(warning));
                self.write_wrapped(&chars, 2, |s, span, text| match span {
                    Span::Bold => s.warning_bold(text),
                    _ => s.warning(text),
                })?;
            }
            Line::Prose(text) => {
                self.write_wrapped(&inline(text), 0, prose_style)?;
            }
            Line::Row { .. } => unreachable!(),
        }
        self.out.flush()
    }

    /// A dim line for things fishmate says itself, like a cut-off answer.
    pub fn note(&mut self, text: &str) -> io::Result<()> {
        self.flush_rows()?;
        self.blank_pending = self.started;
        let chars: Vec<_> = text.chars().map(|c| (c, Span::Plain)).collect();
        self.write_wrapped(&chars, 0, |s, _, text| s.dim(text))?;
        self.out.flush()
    }

    pub fn close(&mut self, footer: Option<&str>) -> io::Result<()> {
        self.flush_rows()?;
        if !self.opened {
            self.clear_status()?;
            return self.out.flush();
        }
        let left = match footer {
            Some(text) => format!("╰─ {text} "),
            None => "╰".to_string(),
        };
        let rule = "─".repeat(self.width.saturating_sub(left.chars().count()));
        writeln!(self.out, "{}", self.style.accent(&format!("{left}{rule}")))?;
        self.out.flush()
    }

    /// Writes the buffered breakdown with the explanations lined up in one column.
    fn flush_rows(&mut self) -> io::Result<()> {
        if self.rows.is_empty() {
            return Ok(());
        }
        // The model sometimes wraps a part in backticks; the part is code anyway.
        let rows: Vec<(Vec<(char, Span)>, String)> = std::mem::take(&mut self.rows)
            .into_iter()
            .map(|(part, text)| {
                let part = part.chars().filter(|&c| c != '`');
                (part.map(|c| (c, Span::Code)).collect(), text)
            })
            .collect();
        let widest = rows
            .iter()
            .map(|(part, _)| part.len())
            .filter(|&w| w <= MAX_PART)
            .max()
            .unwrap_or(0);
        let column = widest + GAP;
        for (mut chars, text) in rows {
            if chars.len() > MAX_PART {
                self.write_wrapped(&chars, 2, prose_style)?;
                chars.clear();
            }
            let padding = column.saturating_sub(chars.len());
            chars.extend(std::iter::repeat_n((' ', Span::Plain), padding));
            chars.extend(inline(&text));
            self.write_wrapped(&chars, column, prose_style)?;
        }
        Ok(())
    }

    /// Wraps `chars` to the frame, indenting continuation lines by `hang`.
    fn write_wrapped(
        &mut self,
        chars: &[(char, Span)],
        hang: usize,
        paint: impl Fn(&Style, Span, &str) -> String,
    ) -> io::Result<()> {
        if self.blank_pending {
            writeln!(self.out, "{}", self.style.accent("│"))?;
            self.blank_pending = false;
        }
        if !self.opened {
            self.open()?;
        }
        self.started = true;
        let room = self.width.saturating_sub(GUTTER).max(20);
        for (i, piece) in wrap(chars, room, room - hang).iter().enumerate() {
            self.write_gutter()?;
            if i > 0 {
                write!(self.out, "{}", " ".repeat(hang))?;
            }
            for (span, text) in group(piece) {
                write!(self.out, "{}", paint(&self.style, span, &text))?;
            }
            writeln!(self.out)?;
        }
        Ok(())
    }

    fn write_gutter(&mut self) -> io::Result<()> {
        write!(self.out, "{}  ", self.style.accent("│"))
    }
}

fn prose_style(style: &Style, span: Span, text: &str) -> String {
    match span {
        Span::Code => style.accent(text),
        Span::Bold => style.bold(text),
        Span::Plain => text.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Span {
    Plain,
    Code,
    Bold,
}

/// Prose with `code` and **bold** marked up, the markers removed.
fn inline(text: &str) -> Vec<(char, Span)> {
    let mut out = Vec::with_capacity(text.len());
    let (mut code, mut bold) = (false, false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '`' {
            code = !code;
        } else if c == '*' && !code && chars.peek() == Some(&'*') {
            chars.next();
            bold = !bold;
        } else {
            let span = match (code, bold) {
                (true, _) => Span::Code,
                (false, true) => Span::Bold,
                _ => Span::Plain,
            };
            out.push((c, span));
        }
    }
    out
}

/// `<file>`, `<device>`: no spaces inside, so fish redirections like
/// `sort <in.txt >out.txt` don't count.
static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^<>\s]+>").unwrap());

/// A command with its <placeholders> marked so they stand out.
fn placeholders(command: &str) -> Vec<(char, Span)> {
    let mut chars: Vec<(char, Span)> = Vec::with_capacity(command.len());
    let mut last = 0;
    for found in PLACEHOLDER.find_iter(command) {
        chars.extend(
            command[last..found.start()]
                .chars()
                .map(|c| (c, Span::Plain)),
        );
        chars.extend(found.as_str().chars().map(|c| (c, Span::Code)));
        last = found.end();
    }
    chars.extend(command[last..].chars().map(|c| (c, Span::Plain)));
    chars
}

/// Greedy word wrap: the first line gets `first` columns, the rest `rest`.
/// Words longer than a line are split.
fn wrap(chars: &[(char, Span)], first: usize, rest: usize) -> Vec<Vec<(char, Span)>> {
    let room = |n: usize| if n == 0 { first } else { rest }.max(1);
    let mut lines: Vec<Vec<(char, Span)>> = vec![Vec::new()];
    for word in chars.split_inclusive(|&(c, _)| c == ' ') {
        let visible = word
            .iter()
            .rposition(|&(c, _)| c != ' ')
            .map_or(0, |i| i + 1);
        let n = lines.len() - 1;
        if !lines[n].is_empty() && lines[n].len() + visible > room(n) {
            lines.push(Vec::new());
        }
        for &(c, span) in word {
            let mut n = lines.len() - 1;
            if lines[n].len() >= room(n) {
                if c == ' ' {
                    continue;
                }
                lines.push(Vec::new());
                n += 1;
            }
            // Leading spaces on the first line are padding (breakdown rows); keep them.
            if c == ' ' && n > 0 && lines[n].is_empty() {
                continue;
            }
            lines[n].push((c, span));
        }
    }
    for line in &mut lines {
        while line.last().is_some_and(|&(c, _)| c == ' ') {
            line.pop();
        }
    }
    lines
}

fn group(line: &[(char, Span)]) -> Vec<(Span, String)> {
    let mut groups: Vec<(Span, String)> = Vec::new();
    for &(c, span) in line {
        match groups.last_mut() {
            Some((last, text)) if *last == span => text.push(c),
            _ => groups.push((span, c.to_string())),
        }
    }
    groups
}

/// The command to hand back: the first `$ ` line, together with any `$ `
/// lines right after it (a multi-line command). With `complete` false (the
/// answer was cut off) a command that runs to the very end may be cut off
/// too, so there is none.
pub fn command(lines: &[String], complete: bool) -> Option<String> {
    let start = lines.iter().position(|l| l.starts_with("$ "))?;
    let run: Vec<&str> = lines[start..]
        .iter()
        .map_while(|l| l.strip_prefix("$ "))
        .map(str::trim_end)
        .collect();
    if !complete && start + run.len() == lines.len() {
        return None;
    }
    // fish indents continuation lines on screen by itself; indentation kept in
    // the buffer would come on top of that.
    let command = run
        .iter()
        .enumerate()
        .map(|(i, line)| if i == 0 { line } else { line.trim_start() })
        .collect::<Vec<_>>()
        .join("\n");
    // Asked not to, the model still sometimes wraps the command in backticks.
    let command = match command.strip_prefix('`').and_then(|c| c.strip_suffix('`')) {
        Some(inner) if !inner.contains('`') => inner.to_string(),
        _ => command,
    };
    (!command.trim().is_empty()).then_some(command)
}

/// Where the first `<placeholder>` starts, counted in characters, the way
/// `commandline --cursor` counts.
pub fn first_placeholder(command: &str) -> Option<usize> {
    let found = PLACEHOLDER.find(command)?;
    Some(command[..found.start()].chars().count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Rgb;
    use crate::style::Colors;

    fn render(answer: &str, width: usize) -> String {
        let mut out = Vec::new();
        let mut frame = Frame::new(&mut out, Style::new(Colors::Off, Rgb(0, 0, 0)), width);
        let mut lines = LineBuffer::default();
        // Feed it in awkward chunks, the way a stream arrives.
        for chunk in answer.as_bytes().chunks(7) {
            for line in lines.push(std::str::from_utf8(chunk).unwrap()) {
                frame.line(&line).unwrap();
            }
        }
        if let Some(line) = lines.finish() {
            frame.line(&line).unwrap();
        }
        frame.close(None).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn draws_the_answer_from_the_mockup() {
        let answer = "\n$ du -ah ~ | sort -rh | head -20\n\n\
            du :: disk usage: how much space files take\n  \
            -a :: include files, not only folders\n  \
            -h :: human-readable sizes (4.2G instead of 4404019)\n\
            sort -rh :: sort by those sizes, biggest first\n\
            head -20 :: keep the first 20 lines\n\n\
            Also good to know: `dust` shows the same thing as a tree.\n\
            It's not installed yet: `paru -S dust`\n\n";
        let expected = "\
╭─ fishmate ────────────────────────────────────────────────────
│  du -ah ~ | sort -rh | head -20
│
│  du          disk usage: how much space files take
│    -a        include files, not only folders
│    -h        human-readable sizes (4.2G instead of 4404019)
│  sort -rh    sort by those sizes, biggest first
│  head -20    keep the first 20 lines
│
│  Also good to know: dust shows the same thing as a tree.
│  It's not installed yet: paru -S dust
╰───────────────────────────────────────────────────────────────
";
        assert_eq!(render(answer, 64), expected);
    }

    #[test]
    fn wraps_long_lines_under_their_column() {
        let answer = "! This deletes every match for good, there is no trash to restore from.\n\
            -delete :: removes each file as soon as it is found, which is why a dry run first matters\n\
            this-part-is-much-too-long-for-the-column :: still readable";
        let expected = "\
╭─ fishmate ────────────────────────────────
│  ! This deletes every match for good,
│    there is no trash to restore from.
│  -delete    removes each file as soon as
│             it is found, which is why a
│             dry run first matters
│  this-part-is-much-too-long-for-the-column
│             still readable
╰───────────────────────────────────────────
";
        assert_eq!(render(answer, 44), expected);
    }

    #[test]
    fn a_word_that_fills_the_line_exactly() {
        let plain = |text: &str| text.chars().map(|c| (c, Span::Plain)).collect::<Vec<_>>();
        let lines: Vec<String> = wrap(&plain("aaaa bbbb cc dd"), 9, 7)
            .iter()
            .map(|line| line.iter().map(|&(c, _)| c).collect())
            .collect();
        assert_eq!(lines, ["aaaa bbbb", "cc dd"]);
        let lines: Vec<String> = wrap(&plain("abcdefghijk"), 4, 4)
            .iter()
            .map(|line| line.iter().map(|&(c, _)| c).collect())
            .collect();
        assert_eq!(lines, ["abcd", "efgh", "ijk"]);
    }

    #[test]
    fn finds_the_command_to_hand_back() {
        let lines = |text: &str| text.lines().map(String::from).collect::<Vec<_>>();
        let answer =
            lines("Here:\n$ function mkcd\n$     mkdir -p $argv; and cd $argv\n$ end\n\n$ later");
        assert_eq!(
            command(&answer, true).as_deref(),
            Some("function mkcd\nmkdir -p $argv; and cd $argv\nend")
        );
        assert_eq!(
            command(&lines("$ `ls -la`"), true).as_deref(),
            Some("ls -la")
        );
        assert_eq!(command(&lines("no command here"), true), None);
        // Cut off: the last line may be half a command.
        assert_eq!(command(&lines("$ rm -rf ~/Down"), false), None);
        assert_eq!(
            command(&lines("$ ls\n\nls :: list"), false).as_deref(),
            Some("ls")
        );
    }

    #[test]
    fn finds_the_first_placeholder() {
        assert_eq!(
            first_placeholder("sudo dd if=<file.iso> of=<device>"),
            Some(11)
        );
        assert_eq!(first_placeholder("echo größe > <file>"), Some(13));
        assert_eq!(first_placeholder("sort <in.txt >out.txt"), None);
    }

    #[test]
    fn classifies_lines() {
        assert_eq!(classify("$ ls -la"), Line::Command("ls -la"));
        assert_eq!(classify("! careful"), Line::Warning("careful"));
        assert_eq!(
            classify("  -a :: all files"),
            Line::Row {
                part: "  -a",
                text: "all files"
            }
        );
        assert_eq!(classify("```fish"), Line::Fence);
        assert_eq!(classify("   "), Line::Blank);
        assert_eq!(classify("plain words"), Line::Prose("plain words"));
    }
}
