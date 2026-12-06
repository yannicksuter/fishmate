//! `fishmate init fish`: the fish functions and the Enter binding.

const FISH: &str = include_str!("init.fish");

/// The fish script with the trigger character from the config filled in.
pub fn fish(trigger: char) -> String {
    let pattern = regex::escape(&trigger.to_string());
    FISH.replace("@TRIGGER@", &fish_quote(&pattern))
}

/// `text` as a single-quoted fish string.
fn fish_quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_the_trigger_as_a_quoted_regex() {
        let script = fish('#');
        assert!(!script.contains("@TRIGGER@"));
        assert!(script.contains(r"'^\s*''\\#''\s*\S'"));
        assert_eq!(fish_quote(r"it's \ ok"), r"'it\'s \\ ok'");
    }
}
