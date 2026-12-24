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

unsafe extern "C" {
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
