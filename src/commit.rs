//! `5w commit`: a commit in a 5w worktree for a caller who can edit its files
//! but not commit there. Git writes a linked worktree's index, HEAD and reflog
//! under `<common>/worktrees/<id>`, which a sandbox keeps read-only; 5w runs as
//! a bare call outside it, so it makes the commit — with the owner's account,
//! for a caller who writes every file it reads. So it runs only hardened
//! (`gate`), finds the worktree as every call finds one (`git::locate`), opens
//! every file itself without following a symlink anywhere on its path
//! (`open_in`), and hands git bytes and index entries, never a path to read;
//! no hook, filter or fsmonitor runs (`git::Shut`). See the README's
//! *Committing from a sandbox*.

use crate::bail;
use crate::git::{self, Shut};
use crate::store::Repo;
use crate::util::Res;
use crate::writable::{self, Part};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CString, OsStr};
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

pub const USAGE: &str = "\
usage: 5w commit [<branch>] -m <message> (--all | -- <path>...)

Commit in the 5w worktree that holds <branch> (default: the one you stand in),
from anywhere: for a session whose sandbox lets it edit the worktree's files but
not commit there. Run it as a bare call, outside the sandbox. Only where the
owner keeps ~/.config/5w/repos (hardened).

  -m <message>   the message; given again, another paragraph (as git commit -m)
  --all          every change: tracked files, and untracked ones not ignored
                 (a sandbox's empty placeholders are left out, and counted)
  -- <path>...   only these, relative to where you stand inside the worktree,
                 else to its top; read literally (no globs or pathspec magic)

Refuses the primary checkout, the trunk and perennial branches, a worktree
outside the worktree root, a detached HEAD, a rebase, merge or cherry-pick in
progress, a path that leaves the worktree (by `..`, or through a symlink),
submodules and nested repositories, a change staged before it ran, any hook
but 5w's own, a filter the worktree's attributes name, commit.gpgsign (it never
signs), a symlink on the way to the branch's ref, reflog or the object store,
a ref or reflog that is no regular file, refs not stored as files (reftable),
and nothing to commit.";

const SHORT: &str = "usage: 5w commit [<branch>] -m <message> (--all | -- <path>...)";

/// The hooks directory entries a commit could run, were hooks not switched off.
const HOOKS: [&str; 7] = [
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "post-index-change",
    "reference-transaction",
    "pre-auto-gc",
];

/// A command that acts in a worktree for a caller who cannot: `5w commit`, and
/// those in `rebase`.
pub struct Who {
    pub name: &'static str,
    /// Whether it makes commits, and is held to what else a commit there would
    /// run: signing, hooks (`HOOKS` and `hooks`) and the drivers `attrs` names.
    pub commits: bool,
    pub hooks: &'static [&'static str],
    pub attrs: &'static [&'static str],
    /// What its git calls run with.
    pub shut: fn(&Path) -> Res<Shut>,
}

const COMMIT: Who = Who {
    name: "5w commit",
    commits: true,
    hooks: &[],
    attrs: &["filter"],
    shut: Shut::new,
};

/// The one place that decides whether `5w commit` or its like (`cmd`) may run at all. Unhardened,
/// the repository is whatever the caller's directory and the worktree's `.git`
/// gitfile lead git to — the caller's choice, with its own config — so a
/// command whose only purpose is to act unsandboxed for that caller runs only
/// where the owner's allowlist pins the repository (`git::hardened`). Relax
/// it here, and only here.
pub fn gate(cmd: &str) -> Res<()> {
    if git::hardened().is_some() {
        return Ok(());
    }
    bail!(
        "{cmd} runs only hardened: the owner lists this repository in ~/.config/5w/repos (see the README, Committing from a sandbox); until then the owner does it"
    )
}

/// Before the repository is opened (which runs git where the caller stands):
/// `Some` for help, or for the gate's refusal; `None` to go on.
pub fn before_repo(args: &[String]) -> Option<Res<()>> {
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-m" | "--message" => i += 1,
            "--" => break,
            "-h" | "--help" => {
                print!("{USAGE}\n");
                return Some(Ok(()));
            }
            _ => {}
        }
        i += 1;
    }
    gate(COMMIT.name).err().map(Err)
}

pub fn run(repo: &Repo, args: &[String]) -> Res<()> {
    let (mut branch, mut msg, mut all, mut paths) = (None, Vec::new(), false, None);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-m" | "--message" => {
                msg.push(args.get(i + 1).ok_or(SHORT)?.clone());
                i += 1;
            }
            "-h" | "--help" => {
                print!("{USAGE}\n");
                return Ok(());
            }
            "--all" => all = true,
            "--" => {
                paths = Some(args[i + 1..].to_vec());
                break;
            }
            f if f.starts_with('-') => {
                return Err(crate::tasks::unknown_flag(
                    repo,
                    "commit",
                    &git::esc_text(f),
                ));
            }
            b if branch.is_none() => branch = Some(b.to_string()),
            _ => bail!("{SHORT}"),
        }
        i += 1;
    }
    let message = msg.join("\n\n");
    if message.trim().is_empty() {
        bail!("a commit needs a message: -m <message> ({SHORT})");
    }
    let paths = match (all, paths) {
        (true, Some(_)) => bail!("--all or paths, not both ({SHORT})"),
        (false, Some(p)) if p.is_empty() => bail!("no path after -- ({SHORT})"),
        (false, None) => bail!("name what to commit: --all, or -- <path>... ({SHORT})"),
        (true, None) => None,
        (false, Some(p)) => Some(p),
    };
    gate(COMMIT.name)?;
    let (branch, top) = worktree(repo, &COMMIT, branch)?;
    let shown = git::esc_path(&top);
    let git_dir = git::worktree_git_dir(&top)?;
    if let Some(what) = in_progress(&git_dir) {
        return Err(in_middle(repo, &top, what));
    }
    let rerun = writable::command_line(&format!("{} commit", repo.cfg.cmd_tasks), args);
    let held = hold(repo, &COMMIT, &branch, &top, &git_dir, &rerun)?;
    let shut = &held.shut;
    let head = format!("refs/heads/{branch}");
    let tip = git::rev(&top, &head).ok_or_else(|| format!("cannot resolve {head}"))?;
    if git::rev(&top, "HEAD").as_deref() != Some(tip.as_str()) {
        bail!("{shown} moved while 5w commit read it; run again");
    }

    // What the caller names, as paths from the top; None for --all.
    let base = fs::canonicalize(&repo.cwd)
        .ok()
        .filter(|c| c.starts_with(&top))
        .unwrap_or_else(|| top.clone());
    let named: Option<Vec<Vec<u8>>> = match &paths {
        None => None,
        Some(p) => Some(
            p.iter()
                .map(|p| inside(&top, &base, p))
                .collect::<Res<_>>()?,
        ),
    };
    let wanted = |path: &[u8]| match &named {
        None => true,
        Some(n) => n.iter().any(|r| under(path, r)),
    };
    // Listed by git; status stores nothing, and nothing it says is content.
    let entries = status(&git::worktree_status(&top, shut)?);
    if let (Some(n), Some(given)) = (&named, &paths) {
        for (r, p) in n.iter().zip(given) {
            // Opened as every path is, unchanged or not: one through a
            // symlink, or a link out, is refused even when git lists nothing.
            let there = r.is_empty() || !matches!(open_in(&top, r)?, Got::Gone);
            if !there && !entries.iter().any(|e| under(e, r)) {
                bail!(
                    "{} is no file in {shown}, and nothing tracked there changed; name a path that is",
                    git::esc_text(p)
                );
            }
        }
    }
    let index = index_entries(&git::index_z(&top, shut)?)?;
    let staged: BTreeSet<Vec<u8>> = split_z(&git::staged_z(&top, shut)?).collect();
    let filemode = filemode(&top);
    let unstage = format!(
        "{} unstage {}",
        repo.cfg.cmd_wt,
        crate::util::shell_word(&branch)
    );
    let not_named = |p: &[u8]| {
        format!(
            "{} was staged before 5w commit ran and is not named; name it too, or drop what is staged (`{unstage}`), then run again",
            git::esc_bytes(p)
        )
    };

    let way =
        "5w commit does not record one — leave it out (name other paths), or the owner commits it";
    // Each wanted path as 5w itself reads it: the entry it gets in the index.
    let mut new: BTreeMap<Vec<u8>, Option<(String, String)>> = BTreeMap::new();
    let mut passed = 0;
    for path in &entries {
        if !wanted(path) {
            continue;
        }
        // Named itself, not only its directory, it is committed as any file is.
        if !named.as_ref().is_some_and(|n| n.contains(path))
            && !index.contains_key(path)
            && git::placeholder(&top.join(OsStr::from_bytes(path)))
        {
            passed += 1;
            continue;
        }
        let entry = read_entry(&top, shut, path, index.get(path), filemode, way)?;
        new.insert(path.clone(), entry);
    }
    // A change staged before this run is refused unless it is exactly what this
    // run stages: committing it would take what someone else staged.
    for s in &staged {
        if !wanted(s) {
            bail!("{}", not_named(s));
        }
        if new.get(s).map(Option::as_ref) != Some(index.get(s)) {
            bail!(
                "{} has a staged version that differs from the file; `{unstage}` drops what is staged and leaves the files, then run again",
                git::esc_bytes(s)
            );
        }
    }
    // The index entries to set, and the ones to put back if the commit fails.
    let mut set: Vec<Change> = Vec::new();
    let mut back: Vec<Change> = Vec::new();
    for (path, entry) in &new {
        let was = index.get(path).cloned();
        if *entry != was {
            set.push((path.clone(), entry.clone()));
            back.push((path.clone(), was));
        }
    }
    if set.is_empty() && staged.is_empty() {
        let left = git::say_placeholders(passed)
            .map(|s| format!(" ({s} left out; one named after -- is committed)"));
        bail!("nothing to commit in {shown}{}", left.unwrap_or_default());
    }
    git::index_info(&top, shut, &index_info(&set, &tip))?;
    let undo = |why: String| -> String {
        match git::index_info(&top, shut, &index_info(&back, &tip)) {
            Ok(()) => format!("{why}; nothing committed in {shown}"),
            Err(e) => format!(
                "{why}; nothing committed in {shown}, and its index could not be put back ({e})"
            ),
        }
    };
    let tree = git::index_tree(&top, shut).map_err(undo)?;
    if git::tree_of(&top, &tip).ok().as_deref() == Some(tree.as_str()) {
        return Err(undo("nothing to commit".into()));
    }
    // Every check that reads hook or filter config is done: from here on, the
    // calls 5w's own check makes in the worktree are shut as well.
    shut.every_call();
    if held.lint
        && let Err(e) = crate::lint::run(&at(repo, &top), &["--staged".to_string()])
    {
        return Err(undo(format!("5w's pre-commit check: {e}")));
    }
    let commit = git::commit_tree_unsigned(&top, &tree, &[&tip], &message).map_err(|e| {
        undo(if e.trim_end().ends_with(':') {
            format!("{} (git gave no reason)", e.trim_end())
        } else {
            e
        })
    })?;
    let subject = message
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    git::move_branch(&top, shut, &branch, &commit, &tip, "5w commit").map_err(undo)?;
    let b = git::esc_text(&branch);
    let next = next_submit(repo, &branch);
    println!(
        "commit: {b} {} {}{next}",
        crate::util::short(&commit),
        git::esc_text(subject)
    );
    if let Some(s) = git::say_placeholders(passed) {
        println!("commit: {s} left out");
    }
    Ok(())
}

/// An index entry's `(mode, oid)`.
pub type Entry = (String, String);

/// An index entry to set: the path, and its mode and object, or none (removed).
pub type Change = (Vec<u8>, Option<Entry>);

/// `list` as `git::index_info` reads it; `sha` is any object id, for its length.
pub fn index_info(list: &[Change], sha: &str) -> Vec<u8> {
    let zero = "0".repeat(sha.len());
    let mut out = Vec::new();
    for (path, e) in list {
        let (mode, oid) = match e {
            Some((m, o)) => (m.as_str(), o.as_str()),
            None => ("0", zero.as_str()),
        };
        out.extend_from_slice(format!("{mode} {oid}\t").as_bytes());
        out.extend_from_slice(path);
        out.push(0);
    }
    out
}

/// Whether git reads the exec bit off the files in `top`.
pub fn filemode(top: &Path) -> bool {
    git::config(top, "core.fileMode").as_deref() != Some("false")
}

/// The index entry `path` gets, read by 5w itself (`open_in`), its content
/// stored; none for a deletion. `was` is the one it has, whose mode stays where
/// git does not read modes off files. `way` ends the refusal of a repository.
pub fn read_entry(
    top: &Path,
    shut: &Shut,
    path: &[u8],
    was: Option<&Entry>,
    filemode: bool,
    way: &str,
) -> Res<Option<Entry>> {
    if path.ends_with(b"/") {
        bail!(
            "{} is a repository inside {}; {way}",
            git::esc_bytes(path),
            git::esc_path(top)
        );
    }
    // A submodule's entry changes only by its own commit, never by what is
    // (or is no longer) in its place here: removed, it is refused too.
    if was.is_some_and(|(m, _)| m == "160000") {
        bail!(
            "{} is a submodule in {}; {way}",
            git::esc_bytes(path),
            git::esc_path(top)
        );
    }
    Ok(match open_in(top, path)? {
        Got::File(f, exec) => {
            let keep = was
                .filter(|_| !filemode)
                .map(|(m, _)| m.clone())
                .filter(|m| m == "100644" || m == "100755");
            let mode = keep.unwrap_or(if exec { "100755" } else { "100644" }.into());
            Some((mode, git::hash_file(top, shut, f)?))
        }
        Got::Link(target) => Some(("120000".into(), git::hash_bytes(top, shut, &target)?)),
        // A directory where a file was: the file's deletion. What is in the
        // directory git lists on its own, a repository with a `/`.
        Got::Gone | Got::Dir => None,
        Got::Other => bail!(
            "{} is not a regular file, symlink or directory (a FIFO, socket or device); remove it, or name other paths",
            git::esc_bytes(path)
        ),
    })
}

/// What `hold` keeps while a command changes a worktree: the lock, and what
/// every git call there runs with.
pub struct Held {
    _lock: Lock,
    pub shut: Shut,
    /// 5w's own pre-commit hook is installed, so its check is to be run.
    lint: bool,
}

/// Everything asked before `who` has git write in the worktree at `top`, on
/// `branch`, for a caller who can write its files: that nothing would sign, run
/// or be skipped unseen, that git can write, and only through real files and
/// directories, and that no other run is at it.
pub fn hold(
    repo: &Repo,
    who: &Who,
    branch: &str,
    top: &Path,
    git_dir: &Path,
    rerun: &str,
) -> Res<Held> {
    let (cmd, shown) = (who.name, git::esc_path(top));
    // The owner's key must not vouch for what the caller wrote: no signature,
    // and no unsigned commit where the owner signs either (it would be the one
    // unsigned commit in a signed history), so the owner commits.
    if who.commits && git::signs_commits(top) {
        bail!(
            "git config sets commit.gpgsign, and {cmd} never signs what its caller wrote with your key; do it in {shown} yourself with git, or set commit.gpgsign false"
        );
    }
    writable::require(
        repo,
        &[
            Part::Path(git_dir.to_path_buf()),
            Part::Path(repo.common.join("objects")),
            Part::Path(repo.common.join("refs/heads").join(branch)),
        ],
        rerun,
    )?;
    // Only the files format's paths are checked for links: reftable's own
    // directory, linked elsewhere, would be followed.
    if let Some(format) = git::config(top, "extensions.refStorage").filter(|f| f != "files") {
        bail!(
            "git config sets extensions.refStorage to {}, and {cmd} writes a branch only where refs are files, whose paths it checks; the owner does it in {shown}",
            git::esc_text(&format)
        );
    }
    git::refuse_linked_ref(&repo.common, &format!("refs/heads/{branch}"))?;
    git::refuse_linked_objects(&repo.common)?;
    let lock = Lock::take(git_dir)?;
    let shut = (who.shut)(top)?;
    let lint = who.commits && hooks(repo, who, top)?;
    for attr in who.attrs {
        undriven(who, top, &shut, attr)?;
    }
    Ok(Held {
        _lock: lock,
        shut,
        lint,
    })
}

/// Whether the path `path` is `r` or below it; everything for `r` empty.
fn under(path: &[u8], r: &[u8]) -> bool {
    let path = path.strip_suffix(b"/").unwrap_or(path);
    r.is_empty() || path == r || path.strip_prefix(r).is_some_and(|s| s.starts_with(b"/"))
}

pub fn split_z(out: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    out.split(|b| *b == 0)
        .filter(|e| !e.is_empty())
        .map(<[u8]>::to_vec)
}

/// `status --porcelain -z --no-renames`, by path: bytes, as on disk.
fn status(out: &[u8]) -> Vec<Vec<u8>> {
    split_z(out)
        .filter(|e| e.len() > 3)
        .map(|e| e[3..].to_vec())
        .collect()
}

/// `ls-files -s -z`: path → (mode, oid), stage 0. An unmerged entry is refused.
fn index_entries(out: &[u8]) -> Res<BTreeMap<Vec<u8>, (String, String)>> {
    let mut m = BTreeMap::new();
    for e in split_z(out) {
        let Some(tab) = e.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let head = String::from_utf8_lossy(&e[..tab]).into_owned();
        let f: Vec<&str> = head.split(' ').collect();
        let path = e[tab + 1..].to_vec();
        if f.get(2) != Some(&"0") {
            bail!(
                "{} is unmerged in the index; the owner resolves it, then run again",
                git::esc_bytes(&path)
            );
        }
        m.insert(
            path,
            (f[0].to_string(), f.get(1).unwrap_or(&"").to_string()),
        );
    }
    Ok(m)
}

/// The branch and the top of the worktree `who` acts in: the one holding
/// `branch`, or the one 5w was started in. Refused unless it is a 5w
/// worktree: registered, under the worktree root, not the primary checkout,
/// on a branch that is neither the trunk nor perennial, nor a symbolic ref.
pub fn worktree(repo: &Repo, who: &Who, branch: Option<String>) -> Res<(String, PathBuf)> {
    let (branch, top) = match branch {
        Some(b) => match git::worktree_of(&repo.primary, &b)? {
            // Checked as every call is: a worktree swapped for a symlink, or
            // whose `.git` no longer links back, is refused here.
            Some(dir) => match git::worktree_top(&dir)? {
                Some(top) => (b, top),
                None => bail!("no worktree for {}", git::esc_text(&b)),
            },
            None => bail!(
                "no worktree holds {} (`{wt} add {word}` makes one; a branch mid-rebase has none: `{wt} rebase {word} --continue` or `--abort`)",
                git::esc_text(&b),
                wt = repo.cfg.cmd_wt,
                word = crate::util::shell_word(&b)
            ),
        },
        None => {
            let Some(top) = git::worktree_top(&repo.cwd)? else {
                bail!(
                    "not in a worktree; name the branch: {} <branch> ...",
                    who.name
                );
            };
            if let Some(what) = in_progress(&git::worktree_git_dir(&top)?) {
                return Err(in_middle(repo, &top, what));
            }
            match git::head_one_level(&top)
                .and_then(|r| r.strip_prefix("refs/heads/").map(String::from))
            {
                Some(b) => (b, top),
                None => bail!(
                    "{} has a detached HEAD; check out a branch to commit on",
                    git::esc_path(&top)
                ),
            }
        }
    };
    allowed(repo, who, &branch, &top)?;
    if git::head_one_level(&top) != Some(format!("refs/heads/{branch}")) {
        bail!(
            "{} no longer has {} checked out; run again",
            git::esc_path(&top),
            git::esc_text(&branch)
        );
    }
    Ok((branch, top))
}

/// Refuse unless the worktree at `top`, which holds `branch` or is rebasing it, is
/// one `who` may act in.
pub fn allowed(repo: &Repo, who: &Who, branch: &str, top: &Path) -> Res<()> {
    let cmd = who.name;
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let shown = git::esc_path(top);
    // The queue lives in the primary checkout, and 5w commits it there itself.
    if real(top) == real(&repo.primary) {
        bail!(
            "{shown} is the primary checkout; {cmd} acts only in a worktree `{} new` made",
            repo.cfg.cmd_wt
        );
    }
    let b = git::esc_text(branch);
    if branch == repo.trunk {
        bail!("{b} is the trunk: queue edits commit themselves, and code lands with ship");
    }
    if repo.is_perennial(branch) {
        bail!("{b} is perennial; {cmd} acts only on a branch it ships");
    }
    // A branch ref that names another would move that one instead.
    if git::symbolic_ref(top, &format!("refs/heads/{branch}")).is_some() {
        bail!("{b} is a symbolic ref to another branch; the owner replaces it with a branch");
    }
    let roots = repo.wt_roots()?;
    if !roots.iter().any(|r| real(top).starts_with(real(r))) {
        bail!(
            "{shown} is not under the worktree root {}; {cmd} acts only in a worktree `{} new` made",
            git::esc_path(&roots[0]),
            repo.cfg.cmd_wt
        );
    }
    Ok(())
}

/// The refusal while `what` is under way in the worktree at `top`.
pub fn in_middle(repo: &Repo, top: &Path, what: &str) -> String {
    let trial = (what == "merge").then(|| crate::merge::ways(repo, top));
    if let Some(ways) = trial.flatten() {
        return format!(
            "{} is in the middle of a merge: {ways}; then run again",
            git::esc_path(top)
        );
    }
    let end = match what {
        "rebase" => format!(
            "`{} rebase --continue` there finishes it, `--abort` drops it",
            repo.cfg.cmd_wt
        ),
        _ => "the owner finishes or aborts it".to_string(),
    };
    format!(
        "{} is in the middle of a {what}; {end}, then run again",
        git::esc_path(top)
    )
}

/// A rebase, merge, cherry-pick, revert or bisect under way in the worktree
/// whose git directory is `git_dir`.
pub fn in_progress(git_dir: &Path) -> Option<&'static str> {
    [
        ("rebase-merge", "rebase"),
        ("rebase-apply", "rebase"),
        ("MERGE_HEAD", "merge"),
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
        ("sequencer", "cherry-pick or revert"),
        ("BISECT_LOG", "bisect"),
    ]
    .into_iter()
    .find(|(f, _)| git_dir.join(f).symlink_metadata().is_ok())
    .map(|(_, what)| what)
}

/// `p`, named by the caller relative to `base` (or absolute), as a path from
/// `top` by its text alone: refused when it leaves `top` or names `.git`.
/// Empty for `top` itself. Symlinks are judged when the file is opened.
fn inside(top: &Path, base: &Path, p: &str) -> Res<Vec<u8>> {
    let named = git::esc_text(p);
    if p.is_empty() {
        bail!("an empty path names nothing to commit");
    }
    let abs = git::lexical(&base.join(p));
    let Ok(rel) = abs.strip_prefix(top) else {
        bail!(
            "{named} is outside the worktree {}; name paths inside it",
            git::esc_path(top)
        );
    };
    if rel
        .components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
    {
        bail!("{named} is in .git, which is not committed; name other paths");
    }
    Ok(rel.as_os_str().as_bytes().to_vec())
}

/// What `open_in` found at a path.
pub enum Got {
    /// A regular file, open, and whether its owner may execute it.
    File(File, bool),
    /// A symlink, by its target (checked to stay inside).
    Link(Vec<u8>),
    /// Nothing there: a deletion.
    Gone,
    Dir,
    /// A FIFO, socket or device.
    Other,
}

// `O_NONBLOCK | O_CLOEXEC` for `openat`: O_NONBLOCK (`util::O_NONBLOCK`) so a
// FIFO put where a file was cannot hold the open (nothing is read from what is
// not a regular file); O_CLOEXEC, which std does not name, so no handle leaks
// into the git calls. Elsewhere `5w commit` refuses (`open_in`).
#[cfg(all(
    any(target_os = "linux", target_os = "android"),
    any(
        target_arch = "x86",
        target_arch = "x86_64",
        target_arch = "aarch64",
        target_arch = "arm",
        target_arch = "riscv32",
        target_arch = "riscv64",
        target_arch = "powerpc",
        target_arch = "powerpc64",
        target_arch = "s390x",
        target_arch = "loongarch64",
        target_arch = "m68k"
    )
))]
const OPEN_FLAGS: Option<i32> = Some(crate::util::O_NONBLOCK | 0o2000000);
#[cfg(target_vendor = "apple")]
const OPEN_FLAGS: Option<i32> = Some(crate::util::O_NONBLOCK | 0x1000000);
/// What `openat` with `O_NOFOLLOW` fails with on a symlink.
#[cfg(any(target_os = "linux", target_os = "android"))]
const ELOOP: i32 = 40;
#[cfg(not(any(target_os = "linux", target_os = "android")))]
const ELOOP: i32 = 62;
#[cfg(not(any(
    all(
        any(target_os = "linux", target_os = "android"),
        any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv32",
            target_arch = "riscv64",
            target_arch = "powerpc",
            target_arch = "powerpc64",
            target_arch = "s390x",
            target_arch = "loongarch64",
            target_arch = "m68k"
        )
    ),
    target_vendor = "apple"
)))]
const OPEN_FLAGS: Option<i32> = None;

unsafe extern "C" {
    fn openat(dirfd: i32, path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    fn readlinkat(
        dirfd: i32,
        path: *const std::ffi::c_char,
        buf: *mut std::ffi::c_char,
        size: usize,
    ) -> isize;
}

/// Open `rel` below `top` one component at a time, each from the directory
/// handle of the one before, never following a symlink: a directory swapped
/// for a link while this runs cannot lead the open outside, as a path handed
/// to git could. A symlink as the last component is read, not followed, and
/// must point inside `top`; one on the way is refused.
pub fn open_in(top: &Path, rel: &[u8]) -> Res<Got> {
    use std::io::ErrorKind;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let Some(flags) = OPEN_FLAGS else {
        bail!("5w cannot open the worktree's files safely on this platform; the owner does this");
    };
    let shown = || git::esc_bytes(rel);
    let mut dir = fs::OpenOptions::new()
        .read(true)
        .custom_flags(crate::util::O_NOFOLLOW)
        .open(top)
        .map_err(|e| format!("{}: {e}", git::esc_path(top)))?;
    let parts: Vec<&[u8]> = rel.split(|b| *b == b'/').collect();
    for (n, name) in parts.iter().enumerate() {
        let last = n + 1 == parts.len();
        if name.is_empty() || *name == b"." || *name == b".." {
            bail!("{} is not a plain path; name another", shown());
        }
        let c = CString::new(*name).map_err(|_| format!("{} holds a NUL", shown()))?;
        // SAFETY: `c` is NUL-terminated and outlives the call; `dir` owns the
        // directory descriptor for its whole duration. O_RDONLY is 0.
        let fd = unsafe { openat(dir.as_raw_fd(), c.as_ptr(), crate::util::O_NOFOLLOW | flags) };
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            let looped = e.raw_os_error() == Some(ELOOP);
            return match e.kind() {
                ErrorKind::NotFound | ErrorKind::NotADirectory => Ok(Got::Gone),
                _ if looped && last => link_in(top, rel, &dir, &c),
                _ if looped => bail!(
                    "{} leads through a symlink; name the path inside the worktree",
                    shown()
                ),
                _ => bail!("{}: {e}", shown()),
            };
        }
        // SAFETY: `fd` was just returned by openat and nothing else owns it.
        let f = unsafe { File::from_raw_fd(fd) };
        let m = f.metadata().map_err(|e| format!("{}: {e}", shown()))?;
        if last {
            return Ok(if m.is_file() {
                Got::File(f, m.permissions().mode() & 0o100 != 0)
            } else if m.is_dir() {
                Got::Dir
            } else {
                Got::Other
            });
        }
        if !m.is_dir() {
            return Ok(Got::Gone); // a file where a directory was: the path is gone
        }
        dir = f;
    }
    Ok(Got::Gone)
}

/// The symlink `name` in `dir` (at `rel` below `top`), by its target, refused
/// when the target leaves `top` by its text.
fn link_in(top: &Path, rel: &[u8], dir: &File, name: &CString) -> Res<Got> {
    use std::os::fd::AsRawFd;
    let mut buf = vec![0u8; 4096];
    loop {
        // SAFETY: `buf` is writable for its length; `name` is NUL-terminated;
        // `dir` owns the descriptor for the call.
        let n = unsafe {
            readlinkat(
                dir.as_raw_fd(),
                name.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        if n < 0 {
            let e = std::io::Error::last_os_error();
            bail!("{}: {e}", git::esc_bytes(rel));
        }
        let n = n as usize;
        if n < buf.len() {
            buf.truncate(n);
            break;
        }
        buf.resize(buf.len() * 2, 0);
    }
    let target = Path::new(OsStr::from_bytes(&buf));
    let parent = Path::new(OsStr::from_bytes(rel))
        .parent()
        .unwrap_or(Path::new(""));
    let lands = git::lexical(&top.join(parent).join(target));
    if !lands.starts_with(top) {
        bail!(
            "{} is a symlink that points outside the worktree; remove it, or point it inside",
            git::esc_bytes(rel)
        );
    }
    Ok(Got::Link(buf))
}

/// Held while one `5w commit` or `5w wt rebase` works in a worktree: a second
/// would commit the first one's paths. An advisory lock (`flock`) on a file in
/// the worktree's own git directory, so it ends with the process however that
/// ends, killed included; the file stays (removing it would let a second run
/// lock a new file while a third holds the old one). Opened without following
/// a symlink or waiting on a FIFO, and only a regular file is locked.
struct Lock {
    _held: File,
}

impl Lock {
    fn take(git_dir: &Path) -> Res<Lock> {
        use std::os::unix::fs::OpenOptionsExt;
        let path = git_dir.join("5w-commit.lock");
        let shown = git::esc_path(&path);
        let f = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .mode(0o600)
            .custom_flags(crate::util::O_NOFOLLOW | crate::util::O_NONBLOCK)
            .open(&path)
            .map_err(|e| match e.raw_os_error() {
                Some(ELOOP) => format!(
                    "{shown} is a symlink; 5w does not lock through one — remove it, then run again"
                ),
                _ => format!("{shown}: {e}"),
            })?;
        if !f.metadata().is_ok_and(|m| m.is_file()) {
            bail!("{shown} is not a regular file; remove it, then run again");
        }
        match f.try_lock() {
            Ok(()) => Ok(Lock { _held: f }),
            Err(fs::TryLockError::WouldBlock) => bail!(
                "another 5w commit is running in this worktree, or a wt rebase or merge (it holds {shown}); run again when it ends"
            ),
            Err(fs::TryLockError::Error(e)) => bail!("{shown}: {e}"),
        }
    }
}

/// Refuse any hook a commit could run but 5w's own pre-commit hook in the
/// owner's place, and any hook git config defines; whether 5w's own is there,
/// to run its check here. Hooks are switched off for every call (`Shut`), so a
/// refusal is about the owner's gate, which skipping would bypass unseen.
fn hooks(repo: &Repo, who: &Who, top: &Path) -> Res<bool> {
    use std::os::unix::fs::PermissionsExt;
    let cmd = who.name;
    if let Some(k) = git::config_hooks(top)?.first() {
        bail!(
            "git config defines hooks ({}); {cmd} runs no hook and will not skip one, so the owner commits, or removes them",
            git::esc_bytes(k)
        );
    }
    let dir = PathBuf::from(git::hooks_dir(top).ok_or("cannot find the hooks directory")?);
    let real = |p: &Path| fs::canonicalize(p).ok();
    let mut lint = false;
    for &kind in HOOKS.iter().chain(who.hooks) {
        let path = dir.join(kind);
        // What git would run: an executable file, through a symlink too.
        if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) {
            continue;
        }
        if kind == "pre-commit" {
            let at = crate::upkeep::HookAt::new(&at(repo, top), kind)?;
            if at.owners()
                && real(&at.path).is_some()
                && real(&at.path) == real(&path)
                && at
                    .read()
                    .ok()
                    .flatten()
                    .is_some_and(|t| crate::upkeep::HookAt::ours(&t))
            {
                lint = true;
                continue;
            }
        }
        bail!(
            "the {kind} hook {} is not 5w's, or is where whoever commits may change it; {cmd} runs no hook and will not skip one, so the owner commits, or removes it",
            git::esc_path(&path)
        );
    }
    Ok(lint)
}

/// Refuse when the attributes the caller writes name, for any path in the
/// worktree, a driver of the kind `attr` (`filter`, `merge`) git config defines.
/// Every call runs with the drivers switched off (`Shut`) and content is hashed
/// without filters, so this keeps out a commit that stores unfiltered what the
/// owner's setup filters, or merges as text what it merges its own way.
fn undriven(who: &Who, top: &Path, shut: &Shut, attr: &str) -> Res<()> {
    let drivers = git::drivers(top, attr)?;
    if drivers.is_empty() {
        return Ok(());
    }
    let paths = git::worktree_paths(top, shut)?;
    if let Some((path, name)) = git::attrs(top, shut, attr, &paths)?
        .into_iter()
        .find(|(_, v)| drivers.contains(v))
    {
        let without = match attr {
            "filter" => "store the file unfiltered",
            _ => "merge the file without it",
        };
        bail!(
            "{} has {attr}={} from the worktree's attributes, a driver git config defines; {} runs no {attr} driver and will not {without}, so the owner does this, or the attribute goes",
            git::esc_bytes(&path),
            git::esc_bytes(&name),
            who.name
        );
    }
    Ok(())
}

/// The repository as seen from the worktree at `top`, for the check 5w's own
/// pre-commit hook runs there (`lint --staged`).
fn at(repo: &Repo, top: &Path) -> Repo {
    Repo {
        cwd: top.to_path_buf(),
        ..repo.clone()
    }
}

/// ` — next: 5w submit <id> <branch>`, when a task names `branch`.
pub fn next_submit(repo: &Repo, branch: &str) -> String {
    task_for(repo, branch)
        .map(|id| {
            format!(
                " — next: {} submit {id} {}",
                repo.cfg.cmd_tasks,
                crate::util::shell_word(branch)
            )
        })
        .unwrap_or_default()
}

/// The open task that names `branch`, or whose suggested branch it is.
fn task_for(repo: &Repo, branch: &str) -> Option<u64> {
    let text = repo.load().ok()?;
    crate::queue::parse(&text)
        .into_iter()
        .filter(|t| t.state != crate::queue::State::Done)
        .find(|t| {
            t.branch.as_deref() == Some(branch) || crate::tasks::suggested_branch(t) == branch
        })
        .map(|t| t.id)
}
