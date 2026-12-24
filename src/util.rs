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
            // `ESC [`, once printed (`out`).
            let m = crate::out::mark();
            format!("{m}{code}m{s}{m}0m")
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

/// Where `rel` leads from the checkout `root`, links followed, when that is
/// inside it: `rel` stays inside by its text (`stays_inside`) and its real
/// path is under `root`'s. None for a path that is not there or leads out,
/// alike, so a caller never tells the two apart.
pub fn resolved_inside(root: &std::path::Path, rel: &str) -> Option<std::path::PathBuf> {
    if !stays_inside(rel) {
        return None;
    }
    let real = root.join(rel).canonicalize().ok()?;
    real.starts_with(root.canonicalize().ok()?).then_some(real)
}

/// `s` as one shell word, to paste back: bare when it is letters, digits and
/// `/._-=:@+,` alone (and starts with no `=`, which zsh expands); else in single
/// quotes, or, with a character in it that would not be seen (`out::unseen`), in
/// `$'...'` with each such character escaped, so the line stays one, nothing raw
/// reaches the terminal and the printer has nothing left to escape.
pub fn shell_word(s: &str) -> String {
    shell_bytes(s.as_bytes())
}

/// `shell_word` of a path, exact where it is not UTF-8 too.
pub fn shell_path(p: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    shell_bytes(p.as_os_str().as_bytes())
}

fn shell_bytes(b: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(b) {
        let plain = |c: &u8| c.is_ascii_alphanumeric() || b"/._-=:@+,".contains(c);
        if !b.is_empty() && b[0] != b'=' && b.iter().all(plain) {
            return s.to_string();
        }
        if !s.chars().any(crate::out::unseen) {
            return format!("'{}'", s.replace('\'', r"'\''"));
        }
    }
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|x| format!("\\x{x:02x}")).collect() };
    let mut out = String::from("$'");
    for chunk in b.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\\' => out.push_str("\\\\"),
                '\'' => out.push_str("\\'"),
                c if crate::out::unseen(c) => {
                    out.push_str(&hex(c.encode_utf8(&mut [0; 4]).as_bytes()))
                }
                c => out.push(c),
            }
        }
        out.push_str(&hex(chunk.invalid()));
    }
    out.push('\'');
    out
}

/// Refuse when a directory between `root` and `rel` is a symlink: a write
/// through one lands wherever it points, a read shows what is there. A missing directory ends the check (it
/// is created, not followed); `rel` itself is the caller's to judge.
pub fn refuse_linked_dirs(root: &std::path::Path, rel: &str) -> Res<()> {
    if let Some(at) = linked_dir(root, rel) {
        bail!(
            "{} is a symlink; 5w reads and writes {rel} only through real directories — replace the link with a directory",
            at.display()
        );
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
            shell_path(path)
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
/// `open(2)`'s `O_NONBLOCK`: a FIFO opens at once rather than waiting for a
/// writer, so the handle can be judged (and refused); a regular file ignores it.
/// Beside `O_NOFOLLOW`, by the same table (MIPS and SPARC keep their own).
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "sparc",
        target_arch = "sparc64"
    ))
))]
pub const O_NONBLOCK: i32 = 0o4000;
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "mips", target_arch = "mips64")
))]
pub const O_NONBLOCK: i32 = 0x80;
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(target_arch = "sparc", target_arch = "sparc64")
))]
pub const O_NONBLOCK: i32 = 0x4000;
#[cfg(any(
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
pub const O_NONBLOCK: i32 = 0x4;
#[cfg(any(target_os = "illumos", target_os = "solaris"))]
pub const O_NONBLOCK: i32 = 0x80;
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

/// `path` open for reading, a symlink in its place refused and a FIFO not
/// waited on: what it is, the caller asks of the handle.
pub fn open_nofollow(path: &std::path::Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)
}

/// What is at `path`, judged by `lstat` before anything opens it: true for a
/// regular file, false for nothing. Anything else is refused in one line: a
/// symlink would be followed, and a FIFO or device would block the open (a
/// FIFO waits for its other end) or read as something else.
pub fn plain_file(path: &std::path::Path) -> Res<bool> {
    let (p, q) = (path.display(), shell_path(path));
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(true),
        Ok(m) if m.file_type().is_symlink() => {
            bail!("{p} is a symlink; 5w does not write through one — remove it (`rm {q}`)")
        }
        Ok(m) if m.is_dir() => {
            bail!("{p} is a directory, not a regular file — remove it (`rm -r {q}`)")
        }
        Ok(_) => bail!("{p} is not a regular file (a FIFO or device?) — remove it (`rm {q}`)"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => bail!("cannot read {p}: {e}"),
    }
}

/// The most 5w reads of a queue or its archive: far past any honest one.
pub const QUEUE_CAP: u64 = 32 << 20;
/// The most 5w reads of `.5w.toml`, the links file or PROTOCOL.md.
pub const SMALL_CAP: u64 = 1 << 20;
/// The most 5w reads of any other file it keeps where its caller may write.
pub const FILE_CAP: u64 = 16 << 20;

/// Read a file 5w keeps where its caller may write (`.git/5w`, the git dir's
/// markers), at most `FILE_CAP` bytes of it: `read_capped`.
pub fn read_nofollow(path: &std::path::Path) -> std::io::Result<String> {
    read_capped(path, FILE_CAP)
}

/// Read a file where 5w's caller may write: only a regular file, judged by
/// `lstat` before the open, so a symlink, FIFO, device or directory in its place
/// is refused (an `ErrorKind::Other` error, its text the refusal; a directory
/// `IsADirectory`), never followed, opened or waited on; absent is `NotFound`. The open still carries
/// `O_NOFOLLOW`, the handle is judged again, and no more than `cap` bytes are
/// read: a larger file is refused. A file swapped for a FIFO between the
/// `lstat` and the open does not make the open wait: it carries `O_NONBLOCK`,
/// and the handle is refused (`read_open`).
pub fn read_capped(path: &std::path::Path, cap: u64) -> std::io::Result<String> {
    let (p, q) = (path.display(), shell_path(path));
    let refuse = |why: String| Err(std::io::Error::other(why));
    let m = std::fs::symlink_metadata(path)?;
    if m.file_type().is_symlink() {
        // Never a copy through the link: that would put what it points at in
        // the checkout, fill the disk from /dev/zero, or wait on a FIFO.
        return refuse(format!(
            "{p} is a symlink; 5w does not read through one — remove it (`rm {q}`) and put the file itself there"
        ));
    }
    if m.is_dir() {
        // Its own kind: nothing to follow or wait on, so `read_in` reads it as absent.
        return Err(std::io::Error::new(
            std::io::ErrorKind::IsADirectory,
            format!("{p} is a directory, not a regular file — remove it (`rm -r {q}`)"),
        ));
    }
    if !m.is_file() {
        return refuse(format!(
            "{p} is not a regular file (a FIFO or device?) — remove it (`rm {q}`)"
        ));
    }
    read_open(path, cap)
}

/// `read_capped` past its `lstat`: open with `O_NOFOLLOW | O_NONBLOCK`, so
/// neither a link nor a FIFO put there meanwhile is followed or waited on, then
/// judge the open handle — a regular file of at most `cap` bytes — and read it.
fn read_open(path: &std::path::Path, cap: u64) -> std::io::Result<String> {
    use std::io::Read;
    let p = path.display();
    let refuse = |why: String| Err(std::io::Error::other(why));
    let too_big = || {
        refuse(format!(
            "{p} is larger than the {} MB 5w reads of it — shrink it, or move it aside",
            cap >> 20
        ))
    };
    let f = open_nofollow(path)?;
    let m = f.metadata()?;
    if !m.is_file() {
        let q = shell_path(path);
        return refuse(format!("{p} is not a regular file — remove it (`rm {q}`)"));
    }
    if m.len() > cap {
        return too_big();
    }
    let mut b = Vec::new();
    f.take(cap + 1).read_to_end(&mut b)?;
    if b.len() as u64 > cap {
        return too_big();
    }
    String::from_utf8(b).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

/// The first directory between `root` and `rel` that is a symlink, if any; a
/// missing one ends the search.
fn linked_dir(root: &std::path::Path, rel: &str) -> Option<std::path::PathBuf> {
    let mut at = root.to_path_buf();
    let mut parts: Vec<_> = std::path::Path::new(rel).components().collect();
    parts.pop();
    for c in parts {
        at.push(c);
        match std::fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => return Some(at),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    None
}

/// Read `rel` in the checkout `root` — the queue, its archive, `.5w.toml`, the
/// links file — through real directories only and by `read_capped`, so what
/// the caller links there from outside is never read or printed. None: absent,
/// or unreadable as before (a directory, not UTF-8, no permission). Err: the
/// one-line refusal for a symlink on the way or a symlink, FIFO or device in its
/// place, or a file over `cap`. A symlink's fix is its `rm`, then, where the
/// branch `trunk` holds `rel` as a regular file, a `git checkout` of it from
/// there.
pub fn read_in(
    root: &std::path::Path,
    rel: &str,
    cap: u64,
    trunk: Option<&str>,
) -> Res<Option<String>> {
    refuse_linked_dirs(root, rel)?;
    let path = root.join(rel);
    if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        let rm = format!("rm {}", shell_path(&path));
        // Never a copy through the link (`read_capped`): the trunk's copy, or none.
        // A link or a directory on the trunk would only be restored as such.
        let regular = |t: &&str| {
            crate::git::tree_entry(root, &format!("refs/heads/{t}"), rel)
                .is_some_and(|e| e.starts_with("100644 ") || e.starts_with("100755 "))
        };
        let fix = match trunk.filter(regular) {
            Some(t) => format!(
                "replace the link with the file (`{rm} && git -C {} checkout {} -- {}`)",
                shell_path(root),
                shell_word(t),
                shell_word(rel)
            ),
            None => format!("remove it (`{rm}`) and put the file itself there"),
        };
        bail!(
            "{} is a symlink; 5w does not read through one — {fix}",
            path.display()
        );
    }
    match read_capped(&path, cap) {
        Ok(s) => Ok(Some(s)),
        // `Other` is only ever a refusal above: std gives OS errors their own kinds.
        Err(e) if e.kind() == std::io::ErrorKind::Other => Err(e.to_string()),
        Err(_) => Ok(None),
    }
}

/// `s` for an error line: control characters escaped (`git::esc_text`) and cut
/// to `n` characters, so text from a file never runs on or rewrites the
/// terminal.
pub fn shown(s: &str, n: usize) -> String {
    truncate(&crate::git::esc_text(s), n)
}

/// `fs::write`, refusing anything but a regular file in `path`'s place.
///
/// Judged by `plain_file` first: a file that is not there is created with
/// `O_EXCL`, so nothing put in its place after the `lstat` is opened; one that
/// is there is opened with `O_NOFOLLOW` and its handle judged again before a
/// byte is written. The race left is the
/// one `read_nofollow` names: a regular file swapped for a FIFO between the
/// `lstat` and the open makes the open wait for a reader.
pub fn write_file(path: &std::path::Path, contents: impl AsRef<[u8]>) -> Res<()> {
    use std::io::Write;
    let cannot = |e: std::io::Error| format!("cannot write {}: {e}", path.display());
    let open = || -> Res<std::io::Result<std::fs::File>> {
        Ok(match plain_file(path)? {
            true => write_options().open(path),
            false => write_options().create_new(true).open(path),
        })
    };
    // Created by someone else between the `lstat` and the open: judge it again.
    let mut f = match open()? {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => open()?,
        r => r,
    }
    .map_err(cannot)?;
    if !f.metadata().map_err(cannot)?.is_file() {
        bail!(
            "{} is not a regular file — remove it (`rm {}`)",
            path.display(),
            shell_path(path)
        );
    }
    f.set_len(0).map_err(cannot)?;
    f.write_all(contents.as_ref()).map_err(cannot)?;
    Ok(())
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
    fn a_fifo_swapped_in_after_the_lstat_is_refused_not_waited_on() {
        // `read_open` is what runs after `read_capped`'s `lstat`: met with a
        // FIFO there, as a swap would leave it, it must return, refusing.
        let d = std::env::temp_dir().join(format!("5w-fifo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let fifo = d.join("TASKS.md");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap();
        assert!(made.success());
        let (tx, rx) = std::sync::mpsc::channel();
        let at = fifo.clone();
        std::thread::spawn(move || {
            let _ = tx.send(super::read_open(&at, 1 << 20).map_err(|e| e.to_string()));
        });
        let r = rx.recv_timeout(std::time::Duration::from_secs(5));
        if r.is_err() {
            // Unblock the waiting open so the thread ends, then fail.
            let _ = std::fs::OpenOptions::new().write(true).open(&fifo);
            panic!("the open waited on a FIFO");
        }
        let err = r.unwrap().unwrap_err();
        assert!(err.contains("is not a regular file"), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_shell_word_is_quoted_for_zsh_unseen_characters_and_raw_bytes() {
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(super::shell_word("=ls"), "'=ls'");
        assert_eq!(super::shell_word("k=v"), "k=v");
        assert_eq!(super::shell_word("a\u{200b}b"), r"$'a\xe2\x80\x8bb'");
        assert_eq!(super::shell_word("a\u{ad}b"), r"$'a\xc2\xadb'");
        let path = |b: &[u8]| super::shell_path(std::ffi::OsStr::from_bytes(b).as_ref());
        assert_eq!(path(b"/a/b"), "/a/b");
        assert_eq!(path(b"/a b"), "'/a b'");
        assert_eq!(path(b"/a\xffb'\n"), r"$'/a\xffb\'\n'");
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
        let line = |tty, env, term, flag| {
            let e = Sty(colour(tty, env, term, flag)).refusal("no task #9");
            crate::out::line(&e).into_owned()
        };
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
