use std::fmt;

use dialoguer::theme::Theme;

/// Custom dialoguer theme that highlights selected items in red and uses
/// inverted video for the active cursor row.
pub struct HighlightTheme;

impl fmt::Debug for HighlightTheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HighlightTheme")
    }
}

impl Theme for HighlightTheme {
    fn format_multi_select_prompt_item(
        &self,
        f: &mut dyn fmt::Write,
        text: &str,
        checked: bool,
        active: bool,
    ) -> fmt::Result {
        match (active, checked) {
            (true, true) => write!(f, "\x1b[7;31m > [x] {text} \x1b[0m"),
            (true, false) => write!(f, "\x1b[7m > [ ] {text} \x1b[0m"),
            (false, true) => write!(f, "   \x1b[31m[x] {text}\x1b[0m"),
            (false, false) => write!(f, "   [ ] {text}"),
        }
    }
}
