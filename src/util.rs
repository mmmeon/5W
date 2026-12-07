use std::io::IsTerminal;

pub type Res<T> = Result<T, String>;

#[macro_export]
macro_rules! bail {
    ($($t:tt)*) => { return Err(format!($($t)*)) };
}

/// Set by `--no-color`, which main strips from the arguments before dispatch.
pub static NO_COLOR_FLAG: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// ANSI styling, off when the stream is not a terminal, NO_COLOR is set, TERM
/// is `dumb` or `--no-color` was given.
pub struct Sty(pub bool);

impl Sty {
    /// Styling for stdout.
    pub fn new() -> Self {
        Self::on(std::io::stdout().is_terminal())
    }
    /// Styling for stderr, where refusals go: its own terminal test, not stdout's.
    pub fn stderr() -> Self {
        Self::on(std::io::stderr().is_terminal())
    }
    fn on(tty: bool) -> Self {
        Sty(colour(
            tty,
            std::env::var_os("NO_COLOR").is_some(),
            std::env::var_os("TERM").as_deref(),
            NO_COLOR_FLAG.load(std::sync::atomic::Ordering::Relaxed),
        ))
    }
    fn wrap(&self, code: &str, s: &str) -> String {
        if self.0 {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
    pub fn bold(&self, s: &str) -> String {
        self.wrap("1", s)
    }
    pub fn dim(&self, s: &str) -> String {
        self.wrap("2", s)
    }
    pub fn red(&self, s: &str) -> String {
        self.wrap("31", s)
    }
    /// The one-line refusal, `5w: <error>`, red when styled.
    pub fn refusal(&self, e: &str) -> String {
        self.red(&format!("5w: {e}"))
    }
}

/// Whether to colour: only on a terminal that is not `TERM=dumb`, with neither
/// NO_COLOR set nor `--no-color` given.
pub fn colour(tty: bool, no_color_env: bool, term: Option<&std::ffi::OsStr>, flag: bool) -> bool {
    tty && !no_color_env && !flag && term.is_none_or(|t| t != "dumb")
}

/// A tool's stderr as one line for a refusal: its non-blank lines, trimmed,
/// joined with `; `.
pub fn one_line(s: &str) -> String {
    let lines: Vec<&str> = s.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines.join("; ")
}

/// `#14`, `14` and `'#14'` all name task 14. Accepting the bare number is what
/// lets zsh users stop quoting: an unquoted `#14` there is a comment.
pub fn parse_id(s: &str) -> Res<u64> {
    let t = s.trim().trim_start_matches('#');
    t.parse::<u64>()
        .map_err(|_| format!("not a task id: {s:?} (want #14 or 14)"))
}

pub fn short(sha: &str) -> &str {
    &sha[..sha.len().min(12)]
}

pub fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n).collect();
        format!("{}…", t.trim_end())
    }
}

// --- paths a caller may choose -------------------------------------------------
//
// The checkout, the worktrees and `.git/5w` may be written by whoever runs 5w
// (an agent in a sandbox, say) while 5w itself runs with more reach. So a path
// read from them names something inside by its text alone, and 5w writes only
// through real directories, never through a symlink in a file's place.

/// A path from a checkout's root that stays in it by its text: not empty,
/// relative, with no `..` component.
pub fn stays_inside(p: &str) -> bool {
    use std::path::Component;
    let path = std::path::Path::new(p);
    !p.is_empty()
        && path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Refuse when a directory between `root` and `rel` is a symlink: a write
/// through one lands wherever it points. A missing directory ends the check (it
/// is created, not followed); `rel` itself is the caller's to judge.
pub fn refuse_linked_dirs(root: &std::path::Path, rel: &str) -> Res<()> {
    let mut at = root.to_path_buf();
    let mut parts: Vec<_> = std::path::Path::new(rel).components().collect();
    parts.pop();
    for c in parts {
        at.push(c);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => bail!(
                "{} is a symlink; 5w writes {rel} only through real directories — replace the link with a directory",
                at.display()
            ),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    Ok(())
}

/// Refuse when `path` is a symlink: what 5w writes there would land wherever
/// it points.
pub fn refuse_link(path: &std::path::Path) -> Res<()> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!(
            "{} is a symlink; 5w does not write through one — remove it (`rm {}`)",
            path.display(),
            path.display()
        );
    }
    Ok(())
}

/// `open(2)`'s `O_NOFOLLOW`, which std does not name: opening a symlink fails.
/// Its value differs by OS and, on Linux, by architecture (the kernel's
/// `asm-generic/fcntl.h` and the per-architecture headers that override it).
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "powerpc",
        target_arch = "powerpc64",
        target_arch = "m68k"
    )
))]
pub const O_NOFOLLOW: i32 = 0o100000;
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "riscv32",
        target_arch = "riscv64",
        target_arch = "s390x",
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "sparc",
        target_arch = "sparc64",
        target_arch = "loongarch64",
        target_arch = "csky",
        target_arch = "hexagon"
    )
))]
pub const O_NOFOLLOW: i32 = 0o400000;
#[cfg(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
pub const O_NOFOLLOW: i32 = 0x100;
#[cfg(any(target_os = "illumos", target_os = "solaris"))]
pub const O_NOFOLLOW: i32 = 0x20000;
// Elsewhere the value is unknown, and no fallback covers for it: the lock, the
// temporary files and the reads below open with this flag alone, no
// `refuse_link` before them, and where there is one it leaves a race. So a
// target this list lacks does not build until its value is added here.
#[cfg(not(any(
    all(
        any(target_os = "linux", target_os = "android"),
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "m68k",
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "s390x",
            target_arch = "mips",
            target_arch = "mips64",
            target_arch = "sparc",
            target_arch = "sparc64",
            target_arch = "loongarch64",
            target_arch = "csky",
            target_arch = "hexagon"
        )
    ),
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly",
    target_os = "illumos",
    target_os = "solaris"
)))]
compile_error!("O_NOFOLLOW is not known for this target: add its value in src/util.rs");

/// Options that open a file for writing and refuse a symlink in its place.
pub fn write_options() -> std::fs::OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).custom_flags(O_NOFOLLOW);
    o
}

/// Read a file 5w keeps where its caller may write (`.git/5w`, the git dir's
/// markers): opened with `O_NOFOLLOW`, so a symlink in its place fails rather
/// than showing what it points at, and only a regular file is read.
pub fn read_nofollow(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(std::io::Error::other("not a regular file"));
    }
    let mut s = String::new();
    f.read_to_string(&mut s)?;
    Ok(s)
}

/// `fs::write`, refusing a symlink in `path`'s place rather than writing where
/// it points.
pub fn write_file(path: &std::path::Path, contents: impl AsRef<[u8]>) -> Res<()> {
    use std::io::Write;
    refuse_link(path)?;
    write_options()
        .create(true)
        .truncate(true)
        .open(path)
        .and_then(|mut f| f.write_all(contents.as_ref()))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{Sty, colour, one_line};
    use std::ffi::OsStr;

    #[test]
    fn o_nofollow_refuses_a_symlink_on_this_target() {
        let d = std::env::temp_dir().join(format!("5w-nofollow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("real"), "keep\n").unwrap();
        std::os::unix::fs::symlink(d.join("real"), d.join("link")).unwrap();
        assert!(super::write_options().open(d.join("link")).is_err());
        assert!(super::write_options().open(d.join("real")).is_ok());
        assert_eq!(std::fs::read_to_string(d.join("real")).unwrap(), "keep\n");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn stays_inside_takes_relative_paths_without_dot_dot() {
        for ok in ["TASKS.md", "docs/CLOSED.md", "./a", "docs/"] {
            assert!(super::stays_inside(ok), "{ok}");
        }
        for bad in ["", "/etc/passwd", "../x", "a/../b", "a/.."] {
            assert!(!super::stays_inside(bad), "{bad}");
        }
    }

    #[test]
    fn colour_is_off_for_dumb_terminals_and_no_color() {
        let xterm = Some(OsStr::new("xterm-256color"));
        assert!(colour(true, false, xterm, false));
        assert!(colour(true, false, None, false));
        assert!(!colour(false, false, xterm, false));
        assert!(!colour(true, true, xterm, false));
        assert!(!colour(true, false, Some(OsStr::new("dumb")), false));
        assert!(!colour(true, false, xterm, true));
    }

    #[test]
    fn one_line_joins_a_tools_stderr() {
        assert_eq!(
            one_line("error: bad\n\nhint: do this\r\n  hint: or that\n"),
            "error: bad; hint: do this; hint: or that"
        );
        assert_eq!(one_line("  \n"), "");
    }

    #[test]
    fn refusal_is_red_only_on_a_colour_terminal_and_otherwise_unchanged() {
        let xterm = Some(OsStr::new("xterm-256color"));
        let line = |tty, env, term, flag| Sty(colour(tty, env, term, flag)).refusal("no task #9");
        assert_eq!(
            line(true, false, xterm, false),
            "\x1b[31m5w: no task #9\x1b[0m"
        );
        for off in [
            line(false, false, xterm, false),
            line(true, true, xterm, false),
            line(true, false, Some(OsStr::new("dumb")), false),
            line(true, false, xterm, true),
            line(false, true, Some(OsStr::new("dumb")), true),
        ] {
            assert_eq!(off, "5w: no task #9");
        }
    }
}
