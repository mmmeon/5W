//! within — make and remove names below a directory through an open handle on it.
//!
//! A path is walked again by every call given it, so a directory checked by
//! path and swapped for a symlink afterwards leads the next call outside. Here
//! each directory is opened from the handle of the one above it, never through
//! a symlink, and what is made or removed is named relative to that handle:
//! a swap later on moves the name, not where 5w writes.

use std::ffi::{CString, OsStr, OsString, c_char, c_int, c_uint};
use std::fs::File;
use std::io::{Error, ErrorKind, Result};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

// `O_PATH | O_CLOEXEC` on Linux: O_PATH so a directory above that can be passed
// through but not listed still opens; O_CLOEXEC so no handle leaks into what
// 5w starts. Elsewhere a directory has to be readable, and where the value of
// O_CLOEXEC is not known the handle is inherited.
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(any(target_arch = "sparc", target_arch = "sparc64"))
))]
const DIR_FLAGS: c_int = 0o10000000 | 0o2000000;
#[cfg(target_vendor = "apple")]
const DIR_FLAGS: c_int = crate::util::O_NONBLOCK | 0x1000000;
#[cfg(not(any(
    all(
        any(target_os = "linux", target_os = "android"),
        not(any(target_arch = "sparc", target_arch = "sparc64"))
    ),
    target_vendor = "apple"
)))]
const DIR_FLAGS: c_int = crate::util::O_NONBLOCK;

// `O_WRONLY | O_CREAT | O_EXCL`, by the table of `util::O_NOFOLLOW`.
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    not(any(
        target_arch = "mips",
        target_arch = "mips64",
        target_arch = "sparc",
        target_arch = "sparc64"
    ))
))]
const NEW_FLAGS: c_int = 1 | 0o100 | 0o200;
#[cfg(any(
    all(
        any(target_os = "linux", target_os = "android"),
        any(target_arch = "mips", target_arch = "mips64")
    ),
    target_os = "illumos",
    target_os = "solaris"
))]
const NEW_FLAGS: c_int = 1 | 0x100 | 0x400;
#[cfg(any(
    all(
        any(target_os = "linux", target_os = "android"),
        any(target_arch = "sparc", target_arch = "sparc64")
    ),
    target_vendor = "apple",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
const NEW_FLAGS: c_int = 1 | 0x200 | 0x800;

unsafe extern "C" {
    fn renameat(from: c_int, old: *const c_char, to: c_int, new: *const c_char) -> c_int;
    fn linkat(
        from: c_int,
        old: *const c_char,
        to: c_int,
        new: *const c_char,
        flags: c_int,
    ) -> c_int;
    fn openat(dirfd: c_int, path: *const c_char, flags: c_int, ...) -> c_int;
    fn mkdirat(dirfd: c_int, path: *const c_char, mode: c_uint) -> c_int;
    fn symlinkat(target: *const c_char, dirfd: c_int, path: *const c_char) -> c_int;
    fn unlinkat(dirfd: c_int, path: *const c_char, flags: c_int) -> c_int;
    fn readlinkat(dirfd: c_int, path: *const c_char, buf: *mut c_char, size: usize) -> isize;
    fn fchdir(fd: c_int) -> c_int;
}

/// An open directory.
pub struct Dir(File);

/// What stands in the way of the directory above a path: the component, from
/// the directory asked, that is a symlink or no directory.
pub enum Above {
    Open(Dir),
    Blocked(PathBuf),
    /// One is not there, and was not to be made.
    Missing,
}

fn c(name: &OsStr) -> Result<CString> {
    CString::new(name.as_bytes()).map_err(|_| ErrorKind::InvalidInput.into())
}

fn done(r: c_int) -> Result<()> {
    if r < 0 {
        return Err(Error::last_os_error());
    }
    Ok(())
}

impl Dir {
    /// Open `path`, absolute and with no symlink in it (`fs::canonicalize`'s
    /// answer): one that has a symlink by now fails as not a directory.
    pub fn open(path: &Path) -> Result<Dir> {
        let root = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(DIR_FLAGS)
            .open("/")?;
        let mut at = Dir(root);
        for part in path.components() {
            match part {
                Component::RootDir => {}
                Component::Normal(n) => at = at.child(n)?,
                _ => return Err(ErrorKind::InvalidInput.into()),
            }
        }
        Ok(at)
    }

    /// Open `path` as it leads now, symlinks followed: for a place no caller writes.
    pub fn at(path: &Path) -> Result<Dir> {
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(DIR_FLAGS)
            .open(path)?;
        if !f.metadata()?.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        Ok(Dir(f))
    }

    /// The directory `name` directly in this one, never through a symlink.
    fn child(&self, name: &OsStr) -> Result<Dir> {
        let n = c(name)?;
        let flags = crate::util::O_NOFOLLOW | DIR_FLAGS;
        // SAFETY: `n` is NUL-terminated and outlives the call; `self` owns the
        // descriptor for its whole duration. O_RDONLY is 0.
        let fd = unsafe { openat(self.0.as_raw_fd(), n.as_ptr(), flags) };
        done(fd)?;
        // SAFETY: `fd` was just returned by openat and nothing else owns it.
        let f = unsafe { File::from_raw_fd(fd) };
        // With O_PATH a symlink opens as itself.
        if !f.metadata()?.is_dir() {
            return Err(ErrorKind::NotADirectory.into());
        }
        Ok(Dir(f))
    }

    /// The directory that holds `rel`, a plain relative path; with `make`, the
    /// ones missing on the way are made.
    pub fn above(&self, rel: &Path, make: bool) -> Result<Above> {
        let mut at = Dir(self.0.try_clone()?);
        let mut walked = PathBuf::new();
        for part in rel.parent().into_iter().flat_map(Path::components) {
            let Component::Normal(name) = part else {
                return Err(ErrorKind::InvalidInput.into());
            };
            walked.push(name);
            let mut next = at.child(name);
            if make && matches!(&next, Err(e) if e.kind() == ErrorKind::NotFound) {
                let n = c(name)?;
                // SAFETY: as in `child`; the mode is cut by the umask.
                match done(unsafe { mkdirat(at.0.as_raw_fd(), n.as_ptr(), 0o777) }) {
                    Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
                    _ => next = at.child(name),
                }
            }
            at = match next {
                Ok(d) => d,
                Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Above::Missing),
                // A symlink opened without O_PATH fails with ELOOP or a like
                // code: what is there now says which it was.
                Err(e) if e.kind() == ErrorKind::NotADirectory || at.read_link(name).is_ok() => {
                    return Ok(Above::Blocked(walked));
                }
                Err(e) => return Err(e),
            };
        }
        Ok(Above::Open(at))
    }

    /// Make `name` in this directory a symlink to `target`.
    pub fn symlink(&self, target: &Path, name: &OsStr) -> Result<()> {
        let (t, n) = (c(target.as_os_str())?, c(name)?);
        // SAFETY: both strings are NUL-terminated and outlive the call; `self`
        // owns the descriptor.
        done(unsafe { symlinkat(t.as_ptr(), self.0.as_raw_fd(), n.as_ptr()) })
    }

    /// Make the file `name`, which must not be there, not even as a symlink. The
    /// handle may be inherited: start nothing while it is open.
    pub fn create(&self, name: &OsStr, mode: c_uint) -> Result<File> {
        let n = c(name)?;
        // SAFETY: as in `child`; the mode is cut by the umask.
        let fd = unsafe { openat(self.0.as_raw_fd(), n.as_ptr(), NEW_FLAGS, mode) };
        done(fd)?;
        // SAFETY: `fd` was just returned by openat and nothing else owns it.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// `name` open for reading, a symlink in its place refused and a FIFO not
    /// waited on (`util::open_nofollow`). The handle may be inherited, as above.
    pub fn file(&self, name: &OsStr) -> Result<File> {
        let n = c(name)?;
        let flags = crate::util::O_NOFOLLOW | crate::util::O_NONBLOCK;
        // SAFETY: as in `child`.
        let fd = unsafe { openat(self.0.as_raw_fd(), n.as_ptr(), flags) };
        done(fd)?;
        // SAFETY: `fd` was just returned by openat and nothing else owns it.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    /// Rename `old` to `new`, both in this directory, over what is there.
    pub fn rename(&self, old: &OsStr, new: &OsStr) -> Result<()> {
        let (fd, o, n) = (self.0.as_raw_fd(), c(old)?, c(new)?);
        // SAFETY: both strings are NUL-terminated and outlive the call; `self`
        // owns the descriptor.
        done(unsafe { renameat(fd, o.as_ptr(), fd, n.as_ptr()) })
    }

    /// Give `old` the second name `new`, both in this directory; it fails where
    /// something is.
    pub fn hard_link(&self, old: &OsStr, new: &OsStr) -> Result<()> {
        let (fd, o, n) = (self.0.as_raw_fd(), c(old)?, c(new)?);
        // SAFETY: as in `rename`.
        done(unsafe { linkat(fd, o.as_ptr(), fd, n.as_ptr(), 0) })
    }

    /// Remove `name`, no directory, from this one.
    pub fn unlink(&self, name: &OsStr) -> Result<()> {
        let n = c(name)?;
        // SAFETY: as in `child`.
        done(unsafe { unlinkat(self.0.as_raw_fd(), n.as_ptr(), 0) })
    }

    /// Where the symlink `name` in this directory points.
    pub fn read_link(&self, name: &OsStr) -> Result<PathBuf> {
        let n = c(name)?;
        let mut buf = vec![0u8; 4096];
        loop {
            // SAFETY: `buf` is writable for its length; the rest as in `child`.
            let len = unsafe {
                readlinkat(
                    self.0.as_raw_fd(),
                    n.as_ptr(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                )
            };
            let Ok(len) = usize::try_from(len) else {
                return Err(Error::last_os_error());
            };
            if len < buf.len() {
                buf.truncate(len);
                return Ok(OsString::from_vec(buf).into());
            }
            buf.resize(buf.len() * 2, 0);
        }
    }

    /// Have `cmd` start in this directory, wherever its path leads by then.
    pub fn start_in(self, cmd: &mut std::process::Command) {
        use std::os::unix::process::CommandExt;
        // SAFETY: the closure runs in the child between fork and exec and calls
        // only fchdir, which is async-signal-safe, on a descriptor it owns.
        unsafe { cmd.pre_exec(move || done(fchdir(self.0.as_raw_fd()))) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #239: a folder swapped for a symlink after it was opened leads nothing
    /// outside: what is made, read, renamed and removed stays in the one opened.
    #[test]
    fn a_folder_swapped_for_a_link_keeps_the_writes() {
        let top = std::env::temp_dir().join(format!("5w-within-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        std::fs::create_dir_all(top.join("out")).unwrap();
        std::fs::write(top.join("out/hook"), "theirs").unwrap();
        let real = top.canonicalize().unwrap();
        let Ok(Above::Open(dir)) = Dir::open(&real).unwrap().above(Path::new("in/hook"), true)
        else {
            panic!("in/ is not open");
        };
        std::fs::rename(top.join("in"), top.join("moved")).unwrap();
        std::os::unix::fs::symlink("out", top.join("in")).unwrap();

        let (new, hook) = (OsStr::new("new"), OsStr::new("hook"));
        assert_eq!(dir.file(hook).unwrap_err().kind(), ErrorKind::NotFound);
        dir.create(new, 0o755).unwrap();
        assert!(dir.create(new, 0o755).is_err());
        dir.hard_link(new, hook).unwrap();
        assert!(dir.hard_link(new, hook).is_err());
        dir.rename(new, hook).unwrap();
        assert!(top.join("moved/hook").is_file());
        dir.unlink(hook).unwrap();
        // A symlink in a file's place is neither opened nor written through.
        dir.symlink(Path::new("../out/hook"), hook).unwrap();
        assert!(dir.file(hook).is_err() && dir.create(hook, 0o755).is_err());
        let out: Vec<_> = std::fs::read_dir(top.join("out")).unwrap().collect();
        assert_eq!(out.len(), 1);
        assert_eq!(std::fs::read(top.join("out/hook")).unwrap(), b"theirs");
        std::fs::remove_dir_all(&top).unwrap();
    }
}
