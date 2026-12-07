//! Whether this process can write the parts of the git directory a command
//! needs, asked by the command once it has parsed its arguments and made its
//! own checks, and before its first write. A sandbox can mount parts of `.git`
//! read-only; a command that found out halfway would leave a branch made and
//! no worktree, or a branch landed and its worktree still there. Every probe
//! here asks the kernel and writes nothing.

use crate::git;
use crate::store::Repo;
use crate::util::Res;
use std::fs;
use std::path::{Path, PathBuf};

/// A part of the repository a command writes.
pub enum Part {
    /// `.git/config`, which git replaces through `config.lock`.
    Config,
    /// A file or directory written, or made: itself when it exists, else the
    /// nearest directory above it, where its making starts.
    Path(PathBuf),
    /// The removal of the worktree at this path: its directory, the directory
    /// holding it, and its own directory under `.git/worktrees`.
    Removal(PathBuf),
}

/// What of `parts` this process cannot change, as a clause naming the path:
/// `None` when every one can be. Not a test of confinement: whoever owns
/// `.git` can make a path here unwritable (`read_only_mount` is that test).
pub fn unwritable(repo: &Repo, parts: &[Part]) -> Option<String> {
    let common = &repo.common;
    let not = |p: &Path| Some(format!("{} cannot be written", p.display()));
    parts.iter().find_map(|part| match part {
        Part::Config => {
            // Git writes the lock beside the file and renames it over: the
            // directory has to take the lock, and a lock already there that
            // is no file (a device a sandbox mounts, say) blocks it for good.
            // A file mounted read-only refuses the rename.
            let cfg = common.join("config");
            let lock = common.join("config.lock");
            let real = fs::canonicalize(&cfg).unwrap_or(cfg.clone());
            if !can_write(common) {
                not(common)
            } else if lock.symlink_metadata().is_ok_and(|m| !m.is_file()) || read_only_mount(&real)
            {
                not(&cfg)
            } else {
                None
            }
        }
        Part::Path(p) => match existing(p) {
            at if can_write(at) => None,
            at => not(at),
        },
        Part::Removal(wt) => {
            let dirs = common.join("worktrees");
            if !can_write(&dirs) {
                return not(&dirs);
            }
            // Git deletes the worktree's files, then its directory, then its
            // own directory under `.git/worktrees`.
            let own = git::worktree_git_dir(wt).ok().map(PathBuf::from);
            let parent = wt.parent().unwrap_or(wt);
            let mut need = vec![wt.as_path(), parent];
            need.extend(own.as_deref());
            if let Some(d) = need.iter().find(|d| !can_write(d)) {
                return not(d);
            }
            let mut under = vec![wt.as_path()];
            under.extend(own.as_deref());
            mount_under(&under)
                .map(|m| format!("{} cannot be removed: it is a mount point", m.display()))
        }
    })
}

/// Refuse, in one line, when `parts` cannot all be changed: `rerun` is the
/// command as run, to run again where they can be.
pub fn require(repo: &Repo, parts: &[Part], rerun: &str) -> Res<()> {
    match unwritable(repo, parts) {
        None => Ok(()),
        Some(what) => Err(format!("{what}; run `{rerun}` where it can be")),
    }
}

/// `base` and `args` as one command line to run again, an argument quoted
/// where a shell would split or expand it: in single quotes, or, with a
/// newline or other control character in it, in `$'...'` so the line stays one.
pub fn command_line(base: &str, args: &[String]) -> String {
    let mut out = base.to_string();
    for a in args {
        out.push(' ');
        let safe = !a.is_empty()
            && a.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"/._-=:@+,".contains(&c));
        if safe {
            out.push_str(a);
        } else if a.chars().any(char::is_control) {
            out.push_str("$'");
            for c in a.chars() {
                match c {
                    '\n' => out.push_str("\\n"),
                    '\t' => out.push_str("\\t"),
                    '\\' => out.push_str("\\\\"),
                    '\'' => out.push_str("\\'"),
                    c if c.is_control() => {
                        let mut b = [0; 4];
                        for byte in c.encode_utf8(&mut b).bytes() {
                            out.push_str(&format!("\\x{byte:02x}"));
                        }
                    }
                    c => out.push(c),
                }
            }
            out.push('\'');
        } else {
            out.push_str(&format!("'{}'", a.replace('\'', r"'\''")));
        }
    }
    out
}

/// Whether `path` is on a read-only mount: asking to write it fails with a
/// read-only-filesystem error (EROFS), and the path is its own real path, no
/// symlink in it. This is the test for "5w is confined", which `unwritable`
/// is not: whoever owns `.git` can take the write bit off a path or put a
/// directory where a lock goes, and both fail here with a permission error
/// or not at all; a mount cannot outlive the namespace of whoever made it, so
/// a caller cannot leave one behind for a 5w run outside it. The safe error
/// is `false`: a path reached through a symlink, a probe that cannot be
/// made, or one the permission bits deny before the mount is asked all read
/// as not confined. A repository on read-only media reads as confined.
pub fn read_only_mount(path: &Path) -> bool {
    if fs::canonicalize(path).ok().as_deref() != Some(path) {
        return false;
    }
    access_w(path).is_err_and(|e| e.kind() == std::io::ErrorKind::ReadOnlyFilesystem)
}

/// `path`, or the nearest directory above it that exists: where its making starts.
fn existing(path: &Path) -> &Path {
    path.ancestors().find(|p| p.exists()).unwrap_or(path)
}

unsafe extern "C" {
    fn access(path: *const std::ffi::c_char, mode: std::ffi::c_int) -> std::ffi::c_int;
}

/// `access(path, W_OK)`: permission bits and a read-only mount both count, and
/// a read-only mount fails with EROFS once the bits allow the write.
fn access_w(path: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    // SAFETY: a NUL-terminated path that outlives the call.
    match unsafe { access(c.as_ptr(), 2) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

fn can_write(path: &Path) -> bool {
    access_w(path).is_ok()
}

/// The first mount point at or under any of `dirs`, which no one can remove: a
/// sandbox mounts a worktree's own git directory writable inside a read-only
/// one, and stub files over a project's root.
fn mount_under(dirs: &[&Path]) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|d| fs::canonicalize(d).ok())
        .collect();
    let table = fs::read("/proc/self/mountinfo").ok()?;
    mount_points(&table).find(|m| dirs.iter().any(|d| m.starts_with(d)))
}

/// The mount points `/proc/self/mountinfo` lists: its fifth field.
fn mount_points(table: &[u8]) -> impl Iterator<Item = PathBuf> + '_ {
    table
        .split(|&b| b == b'\n')
        .filter_map(|l| l.split(|&b| b == b' ').nth(4))
        .map(|m| path_of(unescape(m)))
}

fn path_of(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(bytes))
}

/// A mountinfo path, whose space, tab, newline and backslash are written as
/// `\` and three octal digits; anything else is kept as it is.
fn unescape(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let byte = b
            .get(i + 1..i + 4)
            .filter(|d| b[i] == b'\\' && d.iter().all(|c| (b'0'..=b'7').contains(c)))
            .map(|d| d.iter().fold(0u16, |n, c| n * 8 + u16::from(c - b'0')))
            .and_then(|n| u8::try_from(n).ok());
        match byte {
            Some(c) => {
                out.push(c);
                i += 4;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mountinfo_paths_decode_whole_bytes() {
        assert_eq!(unescape(br"/a\040b"), b"/a b");
        assert_eq!(unescape(br"/a\134b"), br"/a\b");
        // Beyond a byte: kept as written, not a panic.
        assert_eq!(unescape(br"/a\477"), br"/a\477");
        assert_eq!(unescape(br"/a\04"), br"/a\04");
        // Not UTF-8, and still the path it names.
        let line = b"1 2 0:1 / /x/\\377y rw - tmpfs t rw\n";
        let got: Vec<_> = mount_points(line).collect();
        assert_eq!(got, vec![path_of(b"/x/\xffy".to_vec())]);
        // At or under: the root is a mount point, a scratch directory holds none.
        if fs::metadata("/proc/self/mountinfo").is_ok() {
            assert!(mount_under(&[Path::new("/")]).is_some());
            let fresh = std::env::temp_dir().join(format!("5w-unit-mnt-{}", std::process::id()));
            fs::create_dir_all(&fresh).unwrap();
            assert_eq!(mount_under(&[&fresh]), None);
            let _ = fs::remove_dir(&fresh);
        }
    }

    #[test]
    fn command_lines_quote_for_one_line_and_paste_back() {
        let l = |a: &str| command_line("5w x", &[a.to_string()]);
        assert_eq!(l("plain-1.0"), "5w x plain-1.0");
        assert_eq!(l("a b"), "5w x 'a b'");
        assert_eq!(l("it's"), r"5w x 'it'\''s'");
        assert_eq!(l("$HOME"), "5w x '$HOME'");
        assert_eq!(l(""), "5w x ''");
        assert_eq!(l("-m"), "5w x -m");
        assert_eq!(l("a\nb\tc"), r"5w x $'a\nb\tc'");
        assert_eq!(l("a\x01'\\\n$"), r"5w x $'a\x01\'\\\n$'");
        assert_eq!(l("\u{7f}é"), "5w x $'\\x7fé'");
        assert!(!l("s\n\nb").contains('\n'));
    }

    /// A mode set until dropped, restored even when the test fails.
    struct Mode(PathBuf, u32);
    impl Mode {
        fn new(p: &Path, mode: u32) -> Mode {
            use std::os::unix::fs::PermissionsExt;
            let was = fs::metadata(p).unwrap().permissions().mode();
            fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
            Mode(p.to_path_buf(), was)
        }
    }
    impl Drop for Mode {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
        }
    }

    /// What a caller who owns `.git` can do to it does not read as a read-only mount.
    #[test]
    fn a_forged_read_only_git_dir_is_not_a_read_only_mount() {
        let root = std::env::temp_dir().join(format!("5w-unit-rom-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let git = root.join(".git");
        fs::create_dir_all(git.join("config.lock")).unwrap();
        fs::write(git.join("config"), "").unwrap();
        let git = fs::canonicalize(&git).unwrap();
        let cfg = git.join("config");
        {
            let _ro = (Mode::new(&cfg, 0o444), Mode::new(&git, 0o555));
            assert!(!read_only_mount(&cfg));
            assert!(!read_only_mount(&git));
            assert!(!read_only_mount(&git.join("config.lock")));
        }
        // A read-only mount, where this system has one, reads as one; but not
        // through a symlink a caller could plant.
        let table = fs::read("/proc/self/mountinfo").unwrap_or_default();
        let ro = table.split(|&b| b == b'\n').find_map(|l| {
            let f: Vec<&[u8]> = l.split(|&b| b == b' ').collect();
            let p = path_of(unescape(f.get(4)?));
            let opts = std::str::from_utf8(f.get(5)?).ok()?;
            (opts.split(',').any(|o| o == "ro")
                && p.is_dir()
                && fs::canonicalize(&p).ok().as_deref() == Some(p.as_path())
                && access_w(&p).is_err_and(|e| e.kind() == std::io::ErrorKind::ReadOnlyFilesystem))
            .then_some(p)
        });
        if let Some(p) = ro {
            assert!(read_only_mount(&p), "{}", p.display());
            let link = root.join("link");
            std::os::unix::fs::symlink(&p, &link).unwrap();
            assert!(!read_only_mount(&link));
        }
        let _ = fs::remove_dir_all(&root);
    }
}
