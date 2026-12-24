//! What 5w prints, made harmless at the point where it is printed.
//!
//! Paths, branch names, task text, config values and git's own errors are
//! chosen by whoever 5w runs for, and reach the terminal of whoever reads. So
//! `println!`, `print!` and `eprintln!` are, in this crate, the ones below: they
//! escape what a terminal would act on rather than show (`hidden`), and no call
//! site has to remember it.
//!
//! `println!` and `eprintln!` print one line, whatever the values in it hold: a
//! newline in one is written `\n`. `print!` is for text of several lines, whose
//! line breaks are kept; a value in it that must stay on its line goes through
//! `line` first. Both leave a tab and a backslash as they are, so text escaped
//! already (`git::esc_text`, `git::esc_path`) is not escaped twice.

use std::borrow::Cow;
use std::sync::OnceLock;

macro_rules! println {
    ($($t:tt)*) => { ::std::println!("{}", $crate::out::line(&::std::format!($($t)*))) };
}

macro_rules! print {
    ($($t:tt)*) => { ::std::print!("{}", $crate::out::text(&::std::format!($($t)*))) };
}

macro_rules! eprintln {
    ($($t:tt)*) => { ::std::eprintln!("{}", $crate::out::line(&::std::format!($($t)*))) };
}

/// Whether a terminal acts on `c` instead of showing it: a control character
/// (C0, DEL, and C1, where U+009B alone starts an escape sequence), a line or
/// paragraph separator, or a bidirectional control, which reorders the text
/// around it. The zero-width characters are not among them: ordinary text
/// joins emoji and Persian letters with them.
pub fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// `hidden`, or a zero-width character: what a name is shown without
/// (`git::esc_text`), since two names that look the same are not.
pub fn unseen(c: char) -> bool {
    hidden(c) || matches!(c, '\u{200b}'..='\u{200f}' | '\u{feff}')
}

/// `c` written out: `\n`, `\x1b`, `\u{202e}`.
pub fn escaped(c: char) -> String {
    match c {
        '\n' => "\\n".into(),
        c if c.is_control() => format!("\\x{:02x}", c as u32),
        c => format!("\\u{{{:x}}}", c as u32),
    }
}

/// What stands for `ESC [` in a style 5w itself puts on (`util::Sty`), until it
/// is printed: random to this process, so no text it reads can hold it, and an
/// `ESC [` that is not 5w's is escaped even on a terminal.
pub fn mark() -> &'static str {
    use std::hash::{BuildHasher, Hasher};
    static MARK: OnceLock<String> = OnceLock::new();
    MARK.get_or_init(|| {
        let n = std::hash::RandomState::new().build_hasher().finish();
        format!("\x1b<{n:016x}>")
    })
}

/// `s` to print as one line: every `hidden` character but a tab escaped.
pub fn line(s: &str) -> Cow<'_, str> {
    escape(s, false)
}

/// `s` to print as text of several lines: `line`, its line breaks kept.
pub fn text(s: &str) -> Cow<'_, str> {
    escape(s, true)
}

fn escape(s: &str, breaks: bool) -> Cow<'_, str> {
    if !s.chars().any(|c| c != '\t' && hidden(c)) {
        return Cow::Borrowed(s);
    }
    let mut o = String::with_capacity(s.len() + 16);
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if let Some(r) = rest.strip_prefix(mark()) {
            o.push_str("\x1b[");
            rest = r;
            continue;
        }
        let kept = c == '\t' || breaks && (c == '\n' || rest.starts_with("\r\n"));
        match hidden(c) && !kept {
            true => o.push_str(&escaped(c)),
            false => o.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    Cow::Owned(o)
}

#[cfg(test)]
mod tests {
    use super::{line, text};

    #[test]
    fn a_line_stays_one_and_text_keeps_its_breaks() {
        let s = "a\tb\\c\n\x1b[2K\u{7f}\u{9b}2K\u{202e}x\u{2028}";
        let shown = "a\tb\\c\\n\\x1b[2K\\x7f\\x9b2K\\u{202e}x\\u{2028}";
        assert_eq!(line(s), shown);
        // Escaped once only.
        assert_eq!(line(&line(s)), shown);
        assert_eq!(text("a\r\n  b\rc\x1bd\n"), "a\r\n  b\\x0dc\\x1bd\n");
        for plain in [
            "é — → ✓ 日本",
            "\u{1f469}\u{200d}\u{1f4bb}",
            "می\u{200c}خواهم",
        ] {
            assert_eq!(line(plain), plain);
        }
    }

    #[test]
    fn only_a_style_of_5ws_own_reaches_the_terminal() {
        let bold = crate::util::Sty(true).bold("x\x1b[8my");
        assert_eq!(line(&bold), "\x1b[1mx\\x1b[8my\x1b[0m");
        assert_eq!(line("\x1b[1mx\x1b<0>1m"), "\\x1b[1mx\\x1b<0>1m");
    }
}
