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
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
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

/// Why a part cannot be changed here.
pub enum Why {
    /// The path cannot be written.
    Unwritable(PathBuf),
    /// `config.lock` is there as a plain file: another git process holds the
    /// lock, or left it behind (`config_lock`).
    Locked(PathBuf),
    /// `config.lock` is a sandbox's empty placeholder, seen from outside it
    /// (`config_lock`).
    Placeholder(PathBuf),
    /// A mount point at or under what the removal deletes.
    Mounted(PathBuf),
    /// A directory a removal deletes, in the worktree or its own git directory,
    /// that cannot be changed or cannot be listed (`unwritable_dir`).
    Inside(PathBuf),
}

impl Why {
    /// What is in the way, and its own fix where it has one: a clause for a
    /// list (`wt prune`'s kept branches).
    pub fn clause(&self) -> String {
        match self {
            Why::Unwritable(p) => format!("{} cannot be written", p.display()),
            Why::Locked(p) => format!(
                "{} exists — another git process holds the config lock",
                git::esc_path(p)
            ),
            Why::Placeholder(p) => format!(
                "{} is a sandbox's placeholder, not git's lock, and git cannot write the config while it is there",
                git::esc_path(p)
            ),
            Why::Mounted(m) => format!(
                "{} is a mount point, and removing the worktree would delete through it: unmount it (`umount {}`)",
                m.display(),
                crate::util::shell_path(m)
            ),
            // The caller names it: escaped, and one shell word in the command.
            Why::Inside(d) => {
                let (p, can) = (git::esc_path(d), access_wx(d));
                let how = if can.is_ok() { "listed" } else { "changed" };
                // A read-only filesystem answers EROFS, which no mode mends.
                if can.is_err_and(|e| e.raw_os_error() == Some(EROFS)) {
                    return format!("{p} cannot be {how}");
                }
                // A name that is not UTF-8 has no command that would name it.
                let Some(name) = d.to_str() else {
                    return format!("{p} cannot be {how}");
                };
                let fix = command_line("chmod", &["-R".into(), "u+rwX".into(), name.into()]);
                format!("{p} cannot be {how} (`{fix}` if its mode is the cause)")
            }
        }
    }

    /// The one-line refusal, `rerun` the command as run.
    pub fn refusal(&self, rerun: &str) -> String {
        let clause = self.clause();
        match self {
            Why::Unwritable(_) | Why::Inside(_) => {
                format!("{clause}; run `{rerun}` where it can be")
            }
            Why::Locked(p) => format!(
                "{clause}; run `{rerun}` once it is gone, or `rm {}` if it is stale (no git process running)",
                crate::util::shell_path(p)
            ),
            Why::Placeholder(_) => format!(
                "{clause}; run `{rerun}` once no sandboxed session runs in this repository (if it is still there then, it was left behind and can go)"
            ),
            Why::Mounted(_) => format!("{clause}, or run `{rerun}` where it is not mounted"),
        }
    }
}

/// What of `parts` this process cannot change: `None` when every one can be.
/// Not a test of confinement: whoever owns `.git` can make a path here
/// unwritable (`confined` is that test).
pub fn unwritable(repo: &Repo, parts: &[Part]) -> Option<Why> {
    let common = &repo.common;
    parts.iter().find_map(|part| match part {
        Part::Config => {
            // Git writes the lock beside the file and renames it over: the
            // directory has to take the lock, and git will not take one that
            // is already there. A plain file there is another git's lock, or a
            // sandbox's placeholder seen from outside it, and goes away;
            // anything else there (a directory, a device, a file a sandbox
            // mounts) blocks it for good. Nor can the rename replace a mount
            // point, read-only or not.
            let cfg = common.join("config");
            let lock = common.join("config.lock");
            if !can_write(common) {
                Some(Why::Unwritable(common.clone()))
            } else if let Some(why) = config_lock(common) {
                Some(why)
            } else if lock.symlink_metadata().is_ok()
                || mount_root(&cfg) == Some(true)
                || access_w(&cfg).is_err_and(|e| e.kind() == ErrorKind::ReadOnlyFilesystem)
            {
                Some(Why::Unwritable(cfg))
            } else {
                None
            }
        }
        Part::Path(p) => match existing(p) {
            at if can_write(at) => None,
            at => Some(Why::Unwritable(at.to_path_buf())),
        },
        Part::Removal(wt) => {
            let dirs = common.join("worktrees");
            if !can_write(&dirs) {
                return Some(Why::Unwritable(dirs));
            }
            removal_blocker(wt)
        }
    })
}

/// What stops the removal of the worktree at `wt` that is its own, not the
/// whole repository's (`.git/worktrees`): its directory, the one holding it,
/// its own git directory, a mount point at or under it or that directory, or a
/// directory in either that could not be emptied.
pub fn removal_blocker(wt: &Path) -> Option<Why> {
    // Git deletes the worktree's files, then its directory, then its own
    // directory under `.git/worktrees`.
    let own = git::worktree_git_dir(wt).ok();
    let parent = wt.parent().unwrap_or(wt);
    let mut need = vec![wt, parent];
    need.extend(own.as_deref());
    if let Some(d) = need.iter().find(|d| access_wx(d).is_err()) {
        return Some(Why::Unwritable(d.to_path_buf()));
    }
    let mut under = vec![wt];
    under.extend(own.as_deref());
    // Before the walk: a mount inside is refused as one, not walked.
    if let Some(m) = mount_under(&under) {
        return Some(Why::Mounted(m));
    }
    under
        .iter()
        .find_map(|d| unwritable_dir(d))
        .map(Why::Inside)
}

/// What a plain file, no mount point, at `<common>/config.lock` is. A sandbox
/// that protects the path mounts an empty read-only file or `/dev/null` there
/// (inside the sandbox a mount root, and `/dev/null` no plain file: neither is
/// this), and where it did not exist an empty file with no write bit is made on
/// the disk to mount over, which stays while the sandboxed session runs: from
/// outside, a `Placeholder`. Any other is `Locked`: git's own lock its owner can
/// write (but for a moment under a umask that denies it), also with `core.sharedRepository` (git refuses a value that says
/// otherwise) and once it takes the mode of `config`, which git does not
/// rewrite unless it can write it.
pub fn config_lock(common: &Path) -> Option<Why> {
    let lock = common.join("config.lock");
    let meta = lock.symlink_metadata().ok().filter(|m| m.is_file())?;
    if mount_root(&lock) == Some(true) {
        return None;
    }
    // `git::placeholder` is the rule for one among a worktree's files.
    let placeholder = meta.len() == 0 && meta.permissions().mode() & 0o222 == 0;
    Some(match placeholder {
        true => Why::Placeholder(lock),
        false => Why::Locked(lock),
    })
}

/// Doctor's note of a `config.lock` in the way (`config_lock`).
pub fn config_lock_note(common: &Path) -> Option<String> {
    let why = config_lock(common)?;
    let fix = match &why {
        Why::Locked(p) => format!(
            "`rm {}` if it is stale (no git process running)",
            crate::util::shell_path(p)
        ),
        _ => "run what writes the config once no sandboxed session runs in this repository (if it is still there then, it was left behind and can go)".into(),
    };
    Some(format!("{}; {fix}", why.clause()))
}

/// The git config command `cmd` as a note or a refusal names it for a fix: alone where
/// it would run here, else with who runs it. A lock another git holds is soon gone.
pub fn config_fix(repo: &Repo, cmd: &str) -> String {
    match unwritable(repo, &[Part::Config]) {
        None | Some(Why::Locked(_)) => format!("`{cmd}`"),
        // Seen from outside the sandbox, by whoever would run it.
        Some(Why::Placeholder(_)) => {
            format!("run `{cmd}` once no sandboxed session runs in this repository")
        }
        Some(_) => format!(
            "the owner runs `{cmd}` outside the sandbox (.git/config cannot be written here)"
        ),
    }
}

/// The one line for a setting `.git/config` did not take: `what` not
/// recorded, and `cmd`, the command that records it, to run once it can be.
pub fn config_not_recorded(common: &Path, what: &str, cmd: &str) -> String {
    match config_lock(common) {
        Some(why) => format!("{what} not recorded: {}", why.refusal(cmd)),
        None => format!(
            "{what} not recorded: .git/config could not be written; run `{cmd}` where it can be"
        ),
    }
}

/// The first directory at or under `dir` that git cannot empty: one with
/// entries that cannot be changed (that takes write and search), or one that
/// cannot be read, so its entries cannot be listed. That stops `git worktree remove` half done: it deletes the
/// files it can, then fails, with the admin directory gone and the branch left.
/// An empty directory is removed through its parent, so it is not reported; one
/// that cannot be listed is, though git would remove it if it is empty: nothing
/// here can tell. One gone since it was listed (a build at work) is no matter.
/// Symlinks are not followed; `.git` directories of embedded repositories are
/// looked into, as they are deleted too.
fn unwritable_dir(dir: &Path) -> Option<PathBuf> {
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        let entries = match fs::read_dir(&d) {
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => return Some(d),
            Ok(e) => e,
        };
        let mut any = false;
        for e in entries.flatten() {
            any = true;
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                todo.push(e.path());
            }
        }
        if any && access_wx(&d).is_err_and(|e| e.kind() != ErrorKind::NotFound) {
            return Some(d);
        }
    }
    None
}

/// Refuse, in one line, when `parts` cannot all be changed: `rerun` is the
/// command as run, to run again where they can be. Hardened, a planted link
/// that would have git's first write refused (`git::refuse_planted`) is refused
/// here first: a removal takes links and submodules out before git is asked.
pub fn require(repo: &Repo, parts: &[Part], rerun: &str) -> Res<()> {
    git::refuse_planted()?;
    match unwritable(repo, parts) {
        None => Ok(()),
        Some(why) => Err(why.refusal(rerun)),
    }
}

/// `base` and `args` as one command line to run again, each argument one
/// shell word (`util::shell_word`).
pub fn command_line(base: &str, args: &[String]) -> String {
    let mut out = base.to_string();
    for a in args {
        out.push(' ');
        out.push_str(&crate::util::shell_word(a));
    }
    out
}

/// Whether 5w is confined: the repository's `<common>/config` is on a
/// read-only bind mount, as a sandbox that protects it mounts it. Asked of the
/// file itself, opened once with no symlink followed anywhere on its path
/// (`openat2`, `RESOLVE_NO_SYMLINKS`), and then of that open file alone, so
/// nothing swapped on the way afterwards changes the answer: it is a regular
/// file, its mount is read-only (`fstatvfs`, `ST_RDONLY`), and the mount it is
/// on (`mnt_id` in `/proc/self/fdinfo`) is listed in `/proc/self/mountinfo`
/// read-only over a superblock that is not: a bind mount, which only a holder
/// of the mount namespace 5w runs in can make, and which does not outlive the
/// namespace of whoever made it. A caller who owns the rest of `.git` can
/// take write bits off or put a directory where a lock goes, and neither is a
/// mount; one who points 5w at another repository's git directory (a gitfile,
/// `commondir`) is refused before this by `git::discover`, or probes a
/// repository the owner's allowlist names. A repository on read-only media (a
/// read-only file system, not a bind mount) reads as not confined. Everywhere
/// but Linux, never confined: macOS has no bind mount, and any user can attach
/// a disk image read-only that outlives them.
pub fn confined(common: &Path) -> bool {
    on_read_only_bind(&common.join("config"), true)
}

/// Doctor's notes, hardened and confined: `.git/worktrees` when this process
/// can write it, else each worktree's own git directory there that it can.
/// They are trusted: git reads config kept in them (`modules/<name>/config`),
/// so whoever writes one has a 5w run outside the sandbox run their commands.
/// Not confined, everything is writable and the probe says nothing about any
/// sandbox, so nothing is noted.
pub fn open_worktree_notes(common: &Path) -> Vec<String> {
    writable_worktree_dirs(common, git::hardened().is_some() && confined(common))
        .iter()
        .map(|d| {
            format!(
                "{} can be written in this sandbox, so what runs here can plant git config that a 5w outside it obeys; have the sandbox keep all of .git/worktrees read-only and commit with `5w commit`",
                git::esc_path(d)
            )
        })
        .collect()
}

/// `<common>/worktrees` when this process can write it, as a worktree added
/// there is then the caller's whole; else the directories in it, and the
/// `modules` in each, that it can write, sorted. None unless `ask`. A sandbox
/// that mounts something deeper writable is not seen.
fn writable_worktree_dirs(common: &Path, ask: bool) -> Vec<PathBuf> {
    let all = common.join("worktrees");
    if !ask {
        return vec![];
    }
    if can_write(&all) {
        return vec![all];
    }
    let mut dirs: Vec<PathBuf> = fs::read_dir(all)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| {
            [e.path(), e.path().join("modules")]
                .into_iter()
                .find(|d| can_write(d))
        })
        .collect();
    dirs.sort();
    dirs
}

/// `path` opened with no symlink followed is on a read-only bind mount (and,
/// with `file`, a regular file): `confined`.
fn on_read_only_bind(path: &Path, file: bool) -> bool {
    let Ok(f) = handle::open(path) else {
        return false;
    };
    if file && !f.metadata().is_ok_and(|m| m.is_file()) {
        return false;
    }
    let table = fs::read("/proc/self/mountinfo").unwrap_or_default();
    handle::read_only(&f) && handle::mount_id(&f).is_some_and(|id| read_only_bind(&table, id))
}

/// Whether mount `id` is listed in `table` (`/proc/self/mountinfo`) with
/// read-only mount options over read-write superblock options: a bind mount
/// made read-only, which media mounted read-only is not.
fn read_only_bind(table: &[u8], id: u64) -> bool {
    let has = |opts: &[u8], want: &[u8]| opts.split(|&b| b == b',').any(|o| o == want);
    table.split(|&b| b == b'\n').any(|l| {
        let f: Vec<&[u8]> = l.split(|&b| b == b' ').collect();
        // id parent dev root point options [optional...] - type source super
        let Some(sep) = f.iter().skip(6).position(|x| *x == b"-").map(|i| i + 6) else {
            return false;
        };
        f[0] == id.to_string().as_bytes()
            && has(f[5], b"ro")
            && f.get(sep + 3).is_some_and(|s| has(s, b"rw"))
    })
}

/// Whether `path` is the root of a mount, seen now: its mount and its parent
/// directory's differ, each opened with no symlink followed. A path that is
/// not there (ENOENT) is no mount root: a mount the table still lists whose
/// path a later mount above it hid, or that was since removed. None: not
/// known (no `openat2`, refused by a seccomp filter, a symlink on the way, no
/// mount id, or not Linux).
fn mount_root(path: &Path) -> Option<bool> {
    let f = match handle::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Some(false),
        Err(_) => return None,
    };
    let up = handle::open(path.parent()?).ok()?;
    Some(handle::mount_id(&f)? != handle::mount_id(&up)?)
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
    access_as(path, 2)
}

/// `access(path, W_OK | X_OK)`: what adding or removing an entry of a
/// directory takes.
fn access_wx(dir: &Path) -> std::io::Result<()> {
    access_as(dir, 3)
}

fn access_as(path: &Path, mode: std::ffi::c_int) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    // SAFETY: a NUL-terminated path that outlives the call.
    match unsafe { access(c.as_ptr(), mode) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

const EROFS: i32 = 30;

fn can_write(path: &Path) -> bool {
    access_w(path).is_ok()
}

/// A file opened by the kernel with no symlink followed, and what is asked of
/// it. On 64-bit Linux for the architectures whose open flags and `statvfs`
/// layout are written here; elsewhere nothing opens, so nothing is confined
/// and no mount point is confirmed.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "riscv64",
        target_arch = "loongarch64",
        target_arch = "powerpc64",
        target_arch = "s390x"
    )
))]
mod handle {
    use std::ffi::{c_char, c_int, c_long};
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::path::Path;

    const SYS_OPENAT2: c_long = 437;
    const AT_FDCWD: c_int = -100;
    const O_PATH: u64 = 0o10000000;
    const O_CLOEXEC: u64 = 0o2000000;
    const RESOLVE_NO_SYMLINKS: u64 = 0x04;
    const ST_RDONLY: u64 = 1;

    /// `struct open_how`.
    #[repr(C)]
    struct OpenHow {
        flags: u64,
        mode: u64,
        resolve: u64,
    }

    unsafe extern "C" {
        fn syscall(n: c_long, ...) -> c_long;
        fn fstatvfs(fd: c_int, buf: *mut u64) -> c_int;
    }

    /// `path`, absolute, opened `O_PATH` (no read, no write: nothing on the
    /// file runs or changes) and failing at any symlink on the way, the last
    /// component included.
    pub fn open(path: &Path) -> std::io::Result<File> {
        use std::io::{Error, ErrorKind};
        use std::os::unix::ffi::OsStrExt;
        if !path.is_absolute() {
            return Err(Error::from(ErrorKind::InvalidInput));
        }
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(Error::other)?;
        let how = OpenHow {
            flags: O_PATH | O_CLOEXEC,
            mode: 0,
            resolve: RESOLVE_NO_SYMLINKS,
        };
        // SAFETY: openat2 reads the NUL-terminated path and `how`, both alive
        // across the call, and `how`'s size as given; it writes nothing.
        // Every variadic argument a full register: the dirfd sign-extended,
        // the pointers and the size as `c_long`.
        let fd = unsafe {
            syscall(
                SYS_OPENAT2,
                c_long::from(AT_FDCWD),
                c.as_ptr() as *const c_char as c_long,
                &how as *const OpenHow as c_long,
                std::mem::size_of::<OpenHow>() as c_long,
            )
        };
        if fd < 0 {
            return Err(Error::last_os_error());
        }
        let fd = c_int::try_from(fd).map_err(Error::other)?;
        // SAFETY: a descriptor the kernel just opened for this process, which
        // nothing else holds: the File closes it.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// The open file's mount is read-only: `fstatvfs`'s `ST_RDONLY`.
    pub fn read_only(f: &File) -> bool {
        // 64-bit glibc and musl alike: eight 8-byte fields, `f_fsid`, then
        // `f_flag` at index 9, in 112 bytes; the buffer is larger.
        let mut buf = [0u64; 16];
        // SAFETY: fstatvfs writes one `struct statvfs` into a buffer larger
        // than it, owned here, and reads only the descriptor.
        let r = unsafe { fstatvfs(f.as_raw_fd(), buf.as_mut_ptr()) };
        r == 0 && buf[9] & ST_RDONLY != 0
    }

    /// The id of the mount the open file is on, as `/proc/self/mountinfo`
    /// names it: the descriptor's `mnt_id`.
    pub fn mount_id(f: &File) -> Option<u64> {
        let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd())).ok()?;
        info.lines()
            .find_map(|l| l.strip_prefix("mnt_id:"))
            .and_then(|v| v.trim().parse().ok())
    }
}

#[cfg(not(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "riscv64",
        target_arch = "loongarch64",
        target_arch = "powerpc64",
        target_arch = "s390x"
    )
)))]
mod handle {
    use std::fs::File;
    use std::path::Path;
    pub fn open(_: &Path) -> std::io::Result<File> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
    pub fn read_only(_: &File) -> bool {
        false
    }
    pub fn mount_id(_: &File) -> Option<u64> {
        None
    }
}

/// The first mount point at or under any of `dirs`, which no one can remove: a
/// sandbox mounts a worktree's own git directory writable inside a read-only
/// one, and stub files over a project's root; a person, a build cache.
fn mount_under(dirs: &[&Path]) -> Option<PathBuf> {
    let table = fs::read("/proc/self/mountinfo").ok()?;
    mounted_under(&table, dirs, mount_root)
}

/// `mount_under` over `table`: the first mount point listed at or under
/// `dirs` that `is_root` does not say is no mount root now. The table also
/// lists mounts a later mount over a directory above them has hidden, whose
/// path then names an ordinary directory or nothing at all; one that cannot
/// be asked counts.
fn mounted_under(
    table: &[u8],
    dirs: &[&Path],
    is_root: impl Fn(&Path) -> Option<bool>,
) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|d| fs::canonicalize(d).ok())
        .collect();
    mount_points(table)
        .filter(|m| dirs.iter().any(|d| m.starts_with(d)))
        .find(|m| is_root(m) != Some(false))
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
            let was = fs::metadata(p).unwrap().permissions().mode();
            fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
            Mode(p.to_path_buf(), was)
        }
    }
    impl Drop for Mode {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
        }
    }

    /// A scratch directory, canonical, removed when dropped: on every path out
    /// of a test, a failed assertion included.
    struct Scratch(PathBuf);
    impl Scratch {
        fn new(name: &str) -> Scratch {
            let root = std::env::temp_dir().join(format!("5w-unit-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Scratch(fs::canonicalize(&root).unwrap())
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What a caller who owns `.git` can do to it does not read as confined.
    #[test]
    fn a_forged_read_only_git_dir_is_not_confined() {
        let root = Scratch::new("rom");
        let git = root.0.join(".git");
        fs::create_dir_all(git.join("config.lock")).unwrap();
        fs::write(git.join("config"), "").unwrap();
        let cfg = git.join("config");
        // Declared after `root`, so dropped first: the modes come back before
        // the directory is removed.
        let _ro = (Mode::new(&cfg, 0o444), Mode::new(&git, 0o555));
        assert!(!confined(&git));
        assert!(!on_read_only_bind(&git, false));
        assert!(!on_read_only_bind(&git.join("config.lock"), false));
    }

    /// Asked, `.git/worktrees` is named when it takes a write, else each
    /// directory in it that does; not asked, none. A mode stands in for the
    /// read-only mount, which a test cannot make.
    #[test]
    fn a_writable_worktree_git_dir_is_named_only_when_asked() {
        let root = Scratch::new("open-wt");
        let all = root.0.join("worktrees");
        let (open, shut, deep) = (all.join("a-open"), all.join("b-shut"), all.join("c-deep"));
        for d in [&open, &shut, &deep.join("modules")] {
            fs::create_dir_all(d).unwrap();
        }
        fs::write(all.join("file"), "").unwrap();
        assert_eq!(
            writable_worktree_dirs(&root.0, true),
            std::slice::from_ref(&all)
        );
        let _ro = (
            Mode::new(&shut, 0o555),
            Mode::new(&deep, 0o555),
            Mode::new(&all, 0o555),
        );
        if can_write(&shut) {
            println!("skipped: a mode does not stop this user (root)");
            return;
        }
        assert_eq!(
            writable_worktree_dirs(&root.0, true),
            [open, deep.join("modules")]
        );
        assert!(writable_worktree_dirs(&root.0, false).is_empty());
        assert!(writable_worktree_dirs(&root.0.join("none"), true).is_empty());
    }

    /// The mount lines `read_only_bind` reads, and those it must not take for
    /// one: options are whole tokens, never substrings.
    #[test]
    fn only_a_read_only_bind_mount_reads_as_one() {
        let t = b"\
20 1 0:5 / / rw,relatime - ext4 /dev/sda1 rw
21 20 0:5 /r/.git/config /r/.git/config ro,nosuid,relatime shared:4 master:1 - ext4 /dev/sda1 rw,errors=remount-ro
22 20 7:0 / /media ro,relatime - squashfs /dev/loop0 ro
23 20 0:5 /r /a\\040b rw,relatime - ext4 /dev/sda1 rw
25 20 0:5 /y /y ro,relatime - - - rw
26 20 0:5 /z /z ro,relatime
30 20 0:5 /e /e rw,relatime - ext4 /dev/sda1 rw,errors=remount-ro
31 20 0:5 /f /f nosuid,rw,nosymfollow,relatime - ext4 /dev/sda1 rw
32 20 0:5 /g /g ro,relatime - ext4 /dev/sda1 ro,errors=remount-ro
33 20 0:40 / /h ro,relatime - cifs //srv/share ro,vers=3.1.1,rwpidforward,uid=1000
";
        // A bind mount made read-only, optional fields and all.
        assert!(read_only_bind(t, 21));
        // Read-only media, a read-write mount, no such mount: none a read-only
        // bind; a source named `-` still parses.
        assert!(!read_only_bind(t, 22));
        assert!(!read_only_bind(t, 20) && !read_only_bind(t, 23));
        assert!(!read_only_bind(t, 99) && !read_only_bind(t, 2));
        assert!(read_only_bind(t, 25));
        // Read-write mounts, `ro` appearing only inside a superblock token
        // (`errors=remount-ro`): no per-mount option name holds `ro`.
        assert!(!read_only_bind(t, 30) && !read_only_bind(t, 31));
        assert!(!read_only_bind(t, 32));
        // Read-only, over a superblock holding `rw` only inside another token
        // (cifs's `rwpidforward`): media, not a bind.
        assert!(!read_only_bind(t, 33));
        // A line cut short is no mount.
        assert!(!read_only_bind(t, 26));
        assert!(!read_only_bind(b"21 20 0:5 / /c ro - ext4", 21));
    }

    /// Never confined, on any system: a plain read-write file, and a file
    /// reached through a symlink, a symlinked directory or a gitfile. What it
    /// does not prove: that a symlink is refused rather than followed. Every
    /// file here is on a read-write mount, so a probe that followed the links
    /// would answer no as well; that half needs a real read-only bind mount
    /// (`confinement_takes_a_real_bind_and_no_read_only_media`).
    #[test]
    fn confinement_follows_no_symlink() {
        let root = Scratch::new("link");
        let real = root.0.join("real");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("config"), "").unwrap();
        assert!(!confined(&real));
        let link = root.0.join("link");
        std::os::unix::fs::symlink(real.join("config"), &link).unwrap();
        assert!(!on_read_only_bind(&link, true));
        let dir = root.0.join("dir");
        std::os::unix::fs::symlink(&real, &dir).unwrap();
        assert!(!confined(&dir));
        let gitfile = root.0.join(".git");
        fs::write(&gitfile, format!("gitdir: {}\n", real.display())).unwrap();
        assert!(!confined(&gitfile));
    }

    /// The same against the real mounts of this system. Needs, to assert
    /// anything: a read-only bind mount over a regular file (a sandbox that
    /// protects `.git/config` makes one) for the symlink half, and a mount
    /// read-only in its superblock (media) for the other; CI often has neither.
    #[test]
    fn confinement_takes_a_real_bind_and_no_read_only_media() {
        let table = fs::read("/proc/self/mountinfo").unwrap_or_default();
        let lines: Vec<(u64, PathBuf)> = table
            .split(|&b| b == b'\n')
            .filter_map(|l| {
                let f: Vec<&[u8]> = l.split(|&b| b == b' ').collect();
                let id = std::str::from_utf8(f.first()?).ok()?.parse().ok()?;
                Some((id, path_of(unescape(f.get(4)?))))
            })
            .collect();
        let bind = lines.iter().find(|(id, p)| {
            read_only_bind(&table, *id) && p.is_file() && on_read_only_bind(p, true)
        });
        if let Some((_, p)) = bind {
            let root = Scratch::new("bind");
            let link = root.0.join("link");
            std::os::unix::fs::symlink(p, &link).unwrap();
            assert!(!on_read_only_bind(&link, true));
            let dir = root.0.join("dir");
            std::os::unix::fs::symlink(p.parent().unwrap(), &dir).unwrap();
            assert!(!on_read_only_bind(&dir.join(p.file_name().unwrap()), true));
            let gitfile = root.0.join(".git");
            fs::write(
                &gitfile,
                format!("gitdir: {}\n", p.parent().unwrap().display()),
            )
            .unwrap();
            assert!(!confined(&gitfile));
        } else {
            println!("skipped: no read-only bind mount over a file here, so no symlink to one");
        }
        // Media: read-only in its superblock, refused as a read-only file system.
        let media: Vec<&PathBuf> = lines
            .iter()
            .map(|(_, p)| p)
            .filter(|p| {
                access_w(p).is_err_and(|e| e.kind() == ErrorKind::ReadOnlyFilesystem)
                    && handle::open(p).is_ok_and(|f| handle::read_only(&f))
                    && handle::open(p)
                        .ok()
                        .and_then(|f| handle::mount_id(&f))
                        .is_some_and(|id| !read_only_bind(&table, id))
            })
            .collect();
        if media.is_empty() {
            println!("skipped: no mount here is read-only in its superblock");
        }
        for p in media {
            assert!(!on_read_only_bind(p, false), "{}", p.display());
        }
    }

    /// A mount the table lists that a later mount above it hid is no mount
    /// point now, and does not refuse, whether its path names an ordinary
    /// directory or nothing; one that cannot be asked does.
    #[test]
    fn a_hidden_mount_is_no_mount_point() {
        let root = Scratch::new("hid");
        let wt = root.0.join("wt");
        fs::create_dir_all(wt.join("target")).unwrap();
        let t = format!(
            "1 0 0:1 / / rw - ext4 /dev/a rw\n7 1 0:1 /x {} rw - ext4 /dev/a rw\n",
            wt.join("target").display()
        );
        let t = t.as_bytes();
        let want = Some(wt.join("target"));
        assert_eq!(mounted_under(t, &[&wt], |_| Some(true)), want);
        assert_eq!(mounted_under(t, &[&wt], |_| None), want);
        assert_eq!(mounted_under(t, &[&wt], |_| Some(false)), None);
        // Asked of the system, which needs `openat2` (Linux 5.6, and not
        // refused by a seccomp filter): an ordinary directory is no mount root.
        if handle::open(&wt).is_ok() {
            assert_eq!(mount_root(&wt.join("target")), Some(false));
            assert_eq!(mounted_under(t, &[&wt], mount_root), None);
            // Hidden where its path is gone: ENOENT, no mount root either.
            let gone = format!(
                "1 0 0:1 / / rw - ext4 /dev/a rw\n8 1 0:1 /x {} rw - ext4 /dev/a rw\n",
                wt.join("gone").display()
            );
            assert_eq!(mount_root(&wt.join("gone")), Some(false));
            assert_eq!(mounted_under(gone.as_bytes(), &[&wt], mount_root), None);
        } else {
            println!("skipped: openat2 is not available here, so no mount root is asked");
        }
    }
}
