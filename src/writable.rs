//! Whether this process can write the parts of the git directory a command
//! needs, asked before the command changes anything. A sandbox can mount parts
//! of `.git` read-only; a command that found out halfway would leave a branch
//! made and no worktree, or a branch landed and its worktree still there.
//! Every probe here asks the kernel and writes nothing.

use crate::git;
use crate::store::Repo;
use crate::util::Res;
use std::fs;
use std::path::{Path, PathBuf};

/// A part of the git directory a command writes.
pub enum Part {
    /// `.git/config`, which git replaces through `config.lock`.
    Config,
    /// The hooks directory: a hook is made or removed there.
    Hooks,
    /// One hook file, rewritten in place (made in the hooks directory if absent).
    Hook(PathBuf),
    /// `.git/worktrees`, where git makes each worktree's own directory.
    Worktrees,
    /// The worktree at this path, whose directory under `.git/worktrees` git removes.
    Removal(PathBuf),
}

/// The first of `parts` this process cannot write, as the reason: `None` when
/// every one can be. A sandbox that confines 5w shows here, so `None` over
/// every part is also how to tell that 5w is not confined.
pub fn unwritable(repo: &Repo, parts: &[Part]) -> Option<String> {
    let common = &repo.common;
    parts.iter().find_map(|part| match part {
        Part::Config => {
            // Git writes the lock beside the file and renames it over: the
            // directory has to take the lock, and a lock already there that
            // is no file (a device a sandbox mounts, say) blocks it for good.
            // A file mounted read-only refuses the rename.
            let cfg = common.join("config");
            let lock = common.join("config.lock");
            if !can_write(common) {
                Some(common.display().to_string())
            } else if lock.symlink_metadata().is_ok_and(|m| !m.is_file()) || read_only_fs(&cfg) {
                Some(cfg.display().to_string())
            } else {
                None
            }
        }
        Part::Hooks => {
            let dir = PathBuf::from(git::hooks_dir(&repo.primary)?);
            (!can_write(existing(&dir))).then(|| dir.display().to_string())
        }
        Part::Hook(file) => {
            let at = if file.exists() { file } else { existing(file) };
            (!can_write(at)).then(|| file.display().to_string())
        }
        Part::Worktrees => {
            let dir = common.join("worktrees");
            (!can_write(existing(&dir))).then(|| dir.display().to_string())
        }
        Part::Removal(wt) => {
            let dir = common.join("worktrees");
            if !can_write(&dir) {
                return Some(dir.display().to_string());
            }
            let own = PathBuf::from(git::worktree_git_dir(wt).ok()?);
            if !can_write(&own) {
                Some(own.display().to_string())
            } else if mount_point(&own) {
                Some(format!("{} (a mount point)", own.display()))
            } else {
                None
            }
        }
    })
}

/// Refuse `cmd` up front when the git directory will not take what it writes.
pub fn check(repo: &Repo, cmd: &str, rest: &[String]) -> Res<()> {
    if rest.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(());
    }
    let (shown, parts) = match cmd {
        "wt" => (
            format!("{} {}", repo.cfg.cmd_wt, rest.first().map_or("", |s| s)),
            wt_parts(repo, rest)?,
        ),
        "ship" => (repo.cfg.cmd_ship.clone(), ship_parts(repo, rest)?),
        "update-files" => (
            format!("{} update-files", repo.cfg.cmd_tasks),
            stale_hooks(repo)?,
        ),
        "hook" => (
            format!("{} hook", repo.cfg.cmd_tasks),
            hook_parts(repo, rest)?,
        ),
        _ => return Ok(()),
    };
    match unwritable(repo, &parts) {
        None => Ok(()),
        Some(what) => Err(format!(
            "{what} cannot be changed here, and `{}` changes it; run it outside the sandbox",
            shown.trim_end()
        )),
    }
}

fn wt_parts(repo: &Repo, rest: &[String]) -> Res<Vec<Part>> {
    let args: Vec<&String> = rest.iter().skip(1).collect();
    Ok(match rest.first().map(String::as_str) {
        Some("new" | "add") => vec![Part::Worktrees],
        Some("rm" | "remove") => {
            let named = args.iter().find(|a| !a.starts_with("--"));
            match named {
                Some(b) => removal(repo, b)?.into_iter().collect(),
                None => vec![],
            }
        }
        Some("prune") if args.iter().any(|a| *a == "--yes") => vec![Part::Worktrees],
        // `reparent` writes one key, and refuses alone when it cannot; `setup`
        // installs the hook first, so it is stopped before that.
        Some("setup") => vec![Part::Config],
        _ => vec![],
    })
}

/// `ship` removes the shipped branch's worktree once it has landed: asked about
/// before it lands. `--accepted` may ship any branch with a worktree.
fn ship_parts(repo: &Repo, rest: &[String]) -> Res<Vec<Part>> {
    if rest.iter().any(|a| a == "--accepted") {
        let linked = git::worktrees(&repo.primary)?
            .into_iter()
            .any(|w| w.path != repo.primary);
        return Ok(if linked {
            vec![Part::Worktrees]
        } else {
            vec![]
        });
    }
    let mut named = None;
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "-m" | "--message" => i += 1,
            a if a.starts_with('-') => {}
            a => named = named.or(Some(a.to_string())),
        }
        i += 1;
    }
    match named.or_else(|| git::current_branch(&repo.cwd)) {
        Some(b) => Ok(removal(repo, &b)?.into_iter().collect()),
        None => Ok(vec![]),
    }
}

/// The removal of `branch`'s worktree, if it has one other than the primary.
fn removal(repo: &Repo, branch: &str) -> Res<Option<Part>> {
    Ok(git::worktree_of(&repo.primary, branch)?
        .filter(|w| *w != repo.primary)
        .map(Part::Removal))
}

/// The hooks `update-files` would rewrite: ours, from another version.
fn stale_hooks(repo: &Repo) -> Res<Vec<Part>> {
    let mut out = Vec::new();
    for kind in ["pre-commit", "pre-receive"] {
        let path = crate::upkeep::hook_path(repo, kind)?;
        if let Ok(t) = fs::read_to_string(&path)
            && t.contains(crate::upkeep::HOOK_MARK)
            && t != crate::upkeep::hook_script(repo, kind)
        {
            out.push(Part::Hook(path));
        }
    }
    Ok(out)
}

/// `hook install` writes the hook unless it is current; `uninstall` removes it.
fn hook_parts(repo: &Repo, rest: &[String]) -> Res<Vec<Part>> {
    let kind = rest.get(1).map_or("pre-commit", |s| s.as_str());
    if !matches!(kind, "pre-commit" | "pre-receive") {
        return Ok(vec![]);
    }
    let path = crate::upkeep::hook_path(repo, kind)?;
    let have = fs::read_to_string(&path).ok();
    Ok(match rest.first().map(String::as_str) {
        Some("install") if have.as_deref() != Some(&crate::upkeep::hook_script(repo, kind)) => {
            vec![Part::Hook(path)]
        }
        Some("uninstall") if have.is_some() => vec![Part::Hooks],
        _ => vec![],
    })
}

/// `path`, or the nearest directory above it that exists: where its making starts.
fn existing(path: &Path) -> &Path {
    path.ancestors().find(|p| p.exists()).unwrap_or(path)
}

#[cfg(unix)]
unsafe extern "C" {
    fn access(path: *const std::ffi::c_char, mode: std::ffi::c_int) -> std::ffi::c_int;
}

/// `access(path, W_OK)`: permission bits and a read-only mount both count.
#[cfg(unix)]
fn access_w(path: &Path) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(std::io::Error::other)?;
    // SAFETY: a NUL-terminated path that outlives the call.
    match unsafe { access(c.as_ptr(), 2) } {
        0 => Ok(()),
        _ => Err(std::io::Error::last_os_error()),
    }
}

#[cfg(not(unix))]
fn access_w(path: &Path) -> std::io::Result<()> {
    match fs::metadata(path)?.permissions().readonly() {
        true => Err(std::io::ErrorKind::PermissionDenied.into()),
        false => Ok(()),
    }
}

fn can_write(path: &Path) -> bool {
    access_w(path).is_ok()
}

/// On a read-only mount, rather than merely without the write bit.
fn read_only_fs(path: &Path) -> bool {
    access_w(path).is_err_and(|e| e.kind() == std::io::ErrorKind::ReadOnlyFilesystem)
}

/// Whether `dir` is itself a mount point, which no one can remove: a sandbox
/// mounts a worktree's own git directory writable inside a read-only one.
fn mount_point(dir: &Path) -> bool {
    let Ok(dir) = fs::canonicalize(dir) else {
        return false;
    };
    let Ok(table) = fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    table
        .lines()
        .filter_map(|l| l.split(' ').nth(4))
        .any(|m| Path::new(&unescape(m)) == dir)
}

/// A mountinfo path, whose space, tab, newline and backslash are written in octal.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let oct = b
            .get(i + 1..i + 4)
            .filter(|d| d.iter().all(|c| (b'0'..=b'7').contains(c)));
        match (b[i], oct) {
            (b'\\', Some(d)) => {
                out.push((d[0] - b'0') * 64 + (d[1] - b'0') * 8 + (d[2] - b'0'));
                i += 4;
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
