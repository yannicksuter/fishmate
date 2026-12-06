use std::env;

use crate::config::Rgb;

const RESET: &str = "\x1b[0m";
const WARNING: Rgb = Rgb(0xf8, 0x71, 0x71);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Colors {
    Off,
    Ansi256,
    TrueColor,
}

impl Colors {
    pub fn detect(is_terminal: bool) -> Colors {
        let no_color = env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let dumb = env::var("TERM").is_ok_and(|term| term == "dumb");
        if !is_terminal || no_color || dumb {
            return Colors::Off;
        }
        match env::var("COLORTERM").as_deref() {
            Ok("truecolor" | "24bit") => Colors::TrueColor,
            _ => Colors::Ansi256,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Style {
    colors: Colors,
    accent: Rgb,
}

impl Style {
    pub fn new(colors: Colors, accent: Rgb) -> Style {
        Style { colors, accent }
    }

    pub fn accent(&self, text: &str) -> String {
        self.paint(text, &self.fg(self.accent))
    }

    pub fn warning(&self, text: &str) -> String {
        self.paint(text, &self.fg(WARNING))
    }

    pub fn warning_bold(&self, text: &str) -> String {
        self.paint(text, &format!("1;{}", self.fg(WARNING)))
    }

    pub fn bold(&self, text: &str) -> String {
        self.paint(text, "1")
    }

    pub fn dim(&self, text: &str) -> String {
        self.paint(text, "2")
    }

    fn fg(&self, Rgb(r, g, b): Rgb) -> String {
        match self.colors {
            Colors::TrueColor => format!("38;2;{r};{g};{b}"),
            _ => format!("38;5;{}", ansi256(Rgb(r, g, b))),
        }
    }

    fn paint(&self, text: &str, sgr: &str) -> String {
        if self.colors == Colors::Off || text.is_empty() {
            text.to_string()
        } else {
            format!("\x1b[{sgr}m{text}{RESET}")
        }
    }
}

/// The closest color in the xterm 256-color palette: either the 6x6x6 cube
/// or the 24-step gray ramp, whichever is nearer.
fn ansi256(Rgb(r, g, b): Rgb) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let level = |v: u8| -> usize {
        LEVELS
            .iter()
            .enumerate()
            .min_by_key(|&(_, &l)| (i32::from(l) - i32::from(v)).abs())
            .map(|(i, _)| i)
            .unwrap()
    };
    let (ri, gi, bi) = (level(r), level(g), level(b));
    let cube = (LEVELS[ri], LEVELS[gi], LEVELS[bi]);
    let cube_index = 16 + 36 * ri + 6 * gi + bi;

    let average = (u32::from(r) + u32::from(g) + u32::from(b)) / 3;
    let gray_step = (average.saturating_sub(8) / 10).min(23);
    let gray = (8 + 10 * gray_step) as u8;
    let gray_index = 232 + gray_step as usize;

    let distance = |(cr, cg, cb): (u8, u8, u8)| {
        let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        d(cr, r) + d(cg, g) + d(cb, b)
    };
    if distance((gray, gray, gray)) < distance(cube) {
        gray_index as u8
    } else {
        cube_index as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_to_the_nearest_256_color() {
        assert_eq!(ansi256(Rgb(0xa7, 0x8b, 0xfa)), 141); // the default purple
        assert_eq!(ansi256(Rgb(0, 0, 0)), 16);
        assert_eq!(ansi256(Rgb(255, 255, 255)), 231);
        assert_eq!(ansi256(Rgb(128, 128, 128)), 244);
    }

    #[test]
    fn no_escape_codes_when_colors_are_off() {
        let style = Style::new(Colors::Off, Rgb(1, 2, 3));
        assert_eq!(style.accent("du"), "du");
        assert_eq!(style.warning_bold("!"), "!");
    }
}
