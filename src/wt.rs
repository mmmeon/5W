//! One worktree per branch, with the gitignored artifacts a working tree needs
//! symlinked in from the primary. Stacking uses git-town's own config keys, so
//! git-town works on these branches when it is installed and nothing needs it
//! when it is not.

use crate::bail;
use crate::git;
use crate::store::Repo;
use crate::util::{Res, shell_path, shell_word};
use crate::within::{Above, Dir};
use crate::writable::{self, Part};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

pub const USAGE: &str = "\
usage: 5w wt <command> [args]

  new <branch> [--from <parent>] [--install]
        Create <branch> as a child of <parent> (default: the branch checked out
        where you stand, or the trunk) in its own worktree.
  add <branch> [--install]   Worktree for a branch that already exists
  ls                          Worktrees with their parent branch
  reparent <branch> <parent>  Record <parent> as <branch>'s parent; <parent> must be an ancestor
                              of <branch> and not stacked on it
  path <branch>               Print the worktree path: cd \"$(5w wt path <branch>)\"
  rm <branch> [--force]       Remove the worktree; the branch is kept
  prune [--yes]               List branches with no commits past their parent, no task naming
                              them and a clean worktree (or none); --yes removes both
  rebase [<branch>] [--continue | --abort]
                              Replay the branch on its recorded parent, from outside a sandbox that
                              cannot (hardened only). At a conflict it stops and names the files:
                              edit them, then --continue takes every change in the worktree;
                              --abort puts the branch back
  merge [--into trial/<what>] (<branch>... | --continue | --abort)
                              Merge branches, in order, into a trial branch's worktree, to test them
                              together (hardened only). A trial branch is one named trial/<what>
                              that no task names: 5w wt new trial/<what>. At a conflict it stops
                              as rebase does; --abort drops the merge that stopped
  unstage [<branch>]          Put the worktree's index back to HEAD, its files untouched (hardened only)
  link [<branch>|<path>]      Re-link gitignored artifacts into a worktree of this repository
                              (default: the one you stand in; never the primary)
  install [<branch>|<path>]   Run the configured install command in such a worktree
                              (hardened: only sandboxed or at a terminal)
  setup                       Configure git (and git-town, if present). Idempotent
  discard-copy <branch>       Discard the trunk checkout's uncommitted changes when they
                              are exactly <branch>'s diff (as git would stage them); else refuse

Links are shared, not copied: a write through one hits the primary's file.";

pub fn run(repo: &Repo, args: &[String]) -> Res<()> {
    let Some(cmd) = args.first() else {
        print!("{USAGE}\n");
        return Ok(());
    };
    let rest = &args[1..];
    // The commands that take no flag at all; the others check their own.
    if matches!(
        cmd.as_str(),
        "ls" | "list" | "path" | "link" | "install" | "setup" | "discard-copy"
    ) && let Some(f) = rest.iter().find(|a| a.starts_with("--"))
    {
        return Err(unknown_flag(repo, cmd, f));
    }
    // Worktrees settings and the queue names, as the trunk commits them (`wt path` reads neither).
    if cmd == "path" {
        return dispatch(repo, cmd, rest);
    }
    let (judged, note) = crate::lint::under_committed_rules(repo);
    let repo = judged.as_ref().unwrap_or(repo);
    // Said as the uncommitted config is: before the first change, or on the refusal's line.
    let moved = matches!(cmd.as_str(), "new" | "add" | "link" | "install")
        .then(|| moved_note(repo))
        .flatten();
    crate::lint::hold_note(match (note, moved) {
        (Some(a), Some(b)) => Some(format!("{a}; {b}")),
        (a, b) => a.or(b),
    });
    crate::lint::noted(dispatch(repo, cmd, rest))
}

fn dispatch(repo: &Repo, cmd: &str, rest: &[String]) -> Res<()> {
    match cmd {
        "new" => new(repo, rest),
        "add" => add(repo, rest),
        "ls" | "list" => ls(repo),
        "path" => {
            let b = rest.first().ok_or("usage: 5w wt path <branch>")?;
            match git::worktree_of(&repo.primary, b)? {
                Some(p) => {
                    let word = shell_path(&p);
                    println!(
                        "{}",
                        crate::out::exact("the worktree's path", p.to_str(), &word)?
                    );
                    Ok(())
                }
                None => bail!("no worktree for {b}"),
            }
        }
        "rm" | "remove" => {
            let usage = "usage: 5w wt rm <branch> [--force]";
            let (mut branch, mut force) = (None, false);
            for a in rest {
                match a.as_str() {
                    "--force" => force = true,
                    f if f.starts_with("--") => return Err(unknown_flag(repo, cmd, f)),
                    b if branch.is_none() => branch = Some(b),
                    _ => bail!("{usage}"),
                }
            }
            remove(repo, branch.ok_or(usage)?, force, force)
        }
        "reparent" => match rest {
            [b, p] if !b.starts_with("--") && !p.starts_with("--") => reparent(repo, b, p),
            _ => match rest.iter().find(|a| a.starts_with("--")) {
                Some(f) => Err(unknown_flag(repo, cmd, f)),
                None => bail!("usage: 5w wt reparent <branch> <parent>"),
            },
        },
        "prune" => {
            let yes = match rest {
                [] => false,
                [y] if y == "--yes" => true,
                _ => match rest.iter().find(|a| a.starts_with("--") && *a != "--yes") {
                    Some(f) => return Err(unknown_flag(repo, cmd, f)),
                    None => bail!("usage: 5w wt prune [--yes]"),
                },
            };
            prune(repo, yes)
        }
        "rebase" => crate::rebase::run(repo, rest),
        "merge" => crate::merge::run(repo, rest),
        "unstage" => crate::rebase::unstage(repo, rest),
        "link" => link(repo, &target(repo, cmd, rest)?).map(|_| ()),
        "install" => match install(repo, &target(repo, cmd, rest)?)? {
            Some(refused) => Err(refused),
            None => Ok(()),
        },
        "setup" => setup(repo),
        "discard-copy" => {
            let usage = "usage: 5w wt discard-copy <branch>";
            match rest {
                [b] => discard_copy(repo, b),
                _ => bail!("{usage}"),
            }
        }
        _ => bail!("unknown wt command: {cmd} (try: 5w wt help)"),
    }
}

/// A refusal for a `--flag` the wt command does not take, worded as the queue
/// commands word theirs.
pub fn unknown_flag(repo: &Repo, cmd: &str, flag: &str) -> String {
    format!(
        "unknown flag {flag} for wt {cmd} ({} wt {cmd} --help)",
        repo.cfg.cmd_tasks
    )
}

/// The worktree `wt link` or `wt install` acts in: the one `<branch>` has, else the path
/// named, else the one holding the current directory — held to `linkable`.
fn target(repo: &Repo, cmd: &str, rest: &[String]) -> Res<PathBuf> {
    let dest = match rest.first() {
        Some(a) => match git::worktree_of(&repo.primary, a)? {
            Some(p) => p,
            None => repo.cwd.join(a),
        },
        None => git::toplevel(&repo.cwd)
            .map(PathBuf::from)
            .unwrap_or_else(|| repo.cwd.clone()),
    };
    linkable(repo, &dest, cmd)
}

/// `dest`, resolved, when links may go there: the top of a worktree git records for this
/// repository (`<common>/worktrees/*/gitdir`, matched by real path, so a recorded path
/// that now leads through a symlink matches nothing), never the primary and, hardened,
/// under the worktree root. Anything else is refused in one line: an unsandboxed 5w told
/// to link into `~/.local/bin` would plant on PATH whatever the checkout holds.
fn linkable(repo: &Repo, dest: &Path, cmd: &str) -> Res<PathBuf> {
    let w = &repo.cfg.cmd_wt;
    let fix = format!("`{w} ls` lists them; name one: `{w} {cmd} <branch>`");
    let shown = git::esc_path(dest);
    let real = fs::canonicalize(dest)
        .map_err(|e| format!("{shown}: {}; {fix}", git::esc_text(&e.to_string())))?;
    let primary = fs::canonicalize(&repo.primary).unwrap_or_else(|_| repo.primary.clone());
    if real == primary {
        bail!("{shown} is the primary checkout, which links come from, not a worktree; {fix}");
    }
    if !git::worktrees(&repo.primary)?
        .iter()
        .any(|t| t.path == real)
    {
        bail!("{shown} is not the top of a worktree of this repository; {fix}");
    }
    // Its `.git` links back, and nothing on the way is a symlink 5w refuses.
    git::worktree_git_dir(&real)?;
    if git::hardened().is_some() {
        let roots = repo.wt_roots()?;
        let under = roots
            .iter()
            .any(|r| fs::canonicalize(r).is_ok_and(|r| real.starts_with(&r) && real != r));
        if !under {
            bail!(
                "{shown} is not under the worktree root {}; move it there with `git worktree move`, or name another (`{w} ls`)",
                git::esc_path(&roots[0])
            );
        }
    }
    Ok(real)
}

fn slug(b: &str) -> String {
    b.replace('/', "-")
}

fn flags(
    repo: &Repo,
    cmd: &str,
    rest: &[String],
    allowed: &[&str],
) -> Res<(Option<String>, Vec<String>, Option<String>)> {
    let mut branch = None;
    let mut seen = Vec::new();
    let mut from = None;
    let mut i = 0;
    while i < rest.len() {
        let a = &rest[i];
        if a == "--from" && allowed.contains(&"--from") {
            from = Some(rest.get(i + 1).ok_or("--from needs a branch")?.clone());
            i += 1;
        } else if a.starts_with("--") {
            if !allowed.contains(&a.as_str()) {
                return Err(unknown_flag(repo, cmd, a));
            }
            seen.push(a.clone());
        } else if branch.is_none() {
            branch = Some(a.clone());
        } else {
            bail!("unexpected {a:?}");
        }
        i += 1;
    }
    Ok((branch, seen, from))
}

/// A name both git and the queue take as a branch: git's `check-ref-format`
/// lets `@` and `-x` through, which a `branch:` field never holds, so such a
/// branch could never be submitted or shipped.
fn shippable_name(repo: &Repo, branch: &str) -> Res<()> {
    if !crate::config::is_branch_name(branch)
        || git::check_branch_name(&repo.primary, branch).is_err()
    {
        bail!("not a valid branch name: {branch}");
    }
    Ok(())
}

/// The command that deletes `branch` while it is still at `tip`, to paste.
pub fn delete_ref_command(branch: &str, tip: &str) -> String {
    let args = [format!("refs/heads/{branch}"), tip.to_string()];
    writable::command_line("git update-ref -d", &args)
}

/// `branch`'s git-town keys, `(key, value)`: left by an earlier branch of the
/// name, when there is none now. A key with no value is git's `true`.
fn lineage_of(repo: &Repo, branch: &str) -> Vec<(String, String)> {
    let section = format!("git-town-branch.{branch}.");
    git::config_matching_local(&repo.primary, r"^git-town-branch\.")
        .unwrap_or_default()
        .lines()
        .filter(|l| {
            l.strip_prefix(&section)
                .is_some_and(|k| !k.split(' ').next().unwrap_or("").contains('.'))
        })
        .map(|l| l.split_once(' ').unwrap_or((l, "true")))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// Put `branch`'s git-town keys back as `lineage_of` found them. Best-effort.
fn restore_lineage(repo: &Repo, branch: &str, was: &[(String, String)]) {
    git::config_remove_section(&repo.primary, &format!("git-town-branch.{branch}"));
    for (k, v) in was {
        let _ = git::config_add(&repo.primary, k, v);
    }
}

fn new(repo: &Repo, rest: &[String]) -> Res<()> {
    let (branch, seen, from) = flags(repo, "new", rest, &["--from", "--install"])?;
    let branch = branch.ok_or("usage: 5w wt new <branch> [--from <parent>] [--install]")?;
    shippable_name(repo, &branch)?;
    if git::branch_exists(&repo.primary, &branch) {
        bail!(
            "branch {branch} already exists (use: 5w wt add {})",
            shell_word(&branch)
        );
    }
    let parent = from
        .or_else(|| git::current_branch(&repo.cwd))
        .unwrap_or_else(|| repo.trunk.clone());
    if !crate::config::is_branch_name(&parent) {
        bail!("parent {parent:?} is not a branch name 5w takes; name another with --from");
    }
    if !git::branch_exists(&repo.primary, &parent) {
        bail!("parent branch {parent} does not exist");
    }
    checked_patterns(repo)?;
    let root = repo.wt_root()?;
    let dir = root.join(slug(&branch));
    if dir.exists() {
        bail!("{} already exists", dir.display());
    }
    // The parent may have come from the current directory: the rerun names it.
    let mut args = rest.to_vec();
    if !args.iter().any(|a| a == "--from") {
        args.extend(["--from".to_string(), parent.clone()]);
    }
    writable::require(repo, &adding(repo, &root), &rerun(repo, "new", &args))?;
    crate::lint::say_note();
    // Branch off the parent's tip and record the lineage git-town reads. Not
    // `git town append`: that moves the current worktree onto the child.
    // The lineage is best-effort: where `.git/config` is read-only the branch and
    // worktree are still made, and a note names the command that records it.
    // The root first: if it cannot be made, no branch is left behind.
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    git::create_branch(&repo.primary, &branch, &parent)?;
    let tip = git::rev(&repo.primary, &format!("refs/heads/{branch}"));
    let before = lineage_of(repo, &branch);
    let lineage = git::config_set(
        &repo.primary,
        &format!("git-town-branch.{branch}.parent"),
        &parent,
    )
    .and_then(|_| {
        git::config_set(
            &repo.primary,
            &format!("git-town-branch.{branch}.branchtype"),
            "feature",
        )
    });
    if let Err(e) = git::worktree_add(&repo.primary, &dir, &branch) {
        // Git answers with the post-checkout hook's failure once the worktree
        // is whole, and another process can have checked the branch out: a
        // branch some worktree is on, or may be, is never deleted.
        let real = root.canonicalize().map(|r| r.join(slug(&branch)));
        let here = |at: &Path| at == dir || real.as_ref().is_ok_and(|r| at == r);
        let Ok(records) = git::worktrees(&repo.primary) else {
            return Err(format!("{e}; the branch {branch} it made is kept"));
        };
        let named = |w: &&git::Worktree| w.branch.as_deref() == Some(branch.as_str());
        // A dead record, left by a worktree of the name deleted by hand, keeps
        // nothing.
        if let Some(w) = records.iter().filter(named).find(|w| !dead(w)) {
            let more = match here(&w.path) && dir.is_dir() {
                true => format!(
                    "; {branch} and its worktree {} are there all the same: `{}` links it",
                    dir.display(),
                    rerun(repo, "link", std::slice::from_ref(&branch))
                ),
                false => format!("; {branch} is checked out in {}", w.path.display()),
            };
            return Err(format!("{e}{more}"));
        }
        // Only the branch made above, and only while it is still where it was
        // made. The command names that commit too: a branch moved since is
        // not the one to delete.
        if let Some(tip) = tip
            && let Err(d) = git::delete_branch_at(&repo.primary, &branch, &tip)
        {
            return Err(format!(
                "{e}; and the branch {branch} it made was not deleted ({d}): `{}`",
                delete_ref_command(&branch, &tip)
            ));
        }
        restore_lineage(repo, &branch, &before);
        // Git names what clears a record at the new path, not one elsewhere, nor a
        // symlink to nothing: it calls that a path that exists.
        let link = |at: &Path| at.symlink_metadata().is_ok() && nothing_at(at);
        let then = |w: &git::Worktree| match w.locked {
            true => drop_record(w),
            false => format!("then {}", drop_record(w)),
        };
        let clear = if link(&dir) {
            let record = records.iter().find(|w| here(&w.path));
            let more = record.map(|w| format!(", {}", then(w)));
            format!(
                "; it is a symlink to nothing: `rm {}`{}",
                shell_path(&dir),
                more.unwrap_or_default()
            )
        } else if let Some(w) = records.iter().filter(named).find(|w| !here(&w.path)) {
            match link(&w.path) {
                true => format!(
                    "; only a symlink to nothing is there: `rm {}`, {}",
                    shell_path(&w.path),
                    then(w)
                ),
                false => format!("; nothing is there: {}", drop_record(w)),
            }
        } else {
            String::new()
        };
        return Err(e + &clear);
    }
    link(repo, &dir)?;
    if seen.iter().any(|s| s == "--install") {
        install_or_note(repo, &dir)?;
    }
    if lineage.is_err() {
        let what = format!("{branch}'s parent");
        println!(
            "wt: {}",
            config_unwritable(repo, &what, &reparenting(&branch, &parent))
        );
    }
    print!(
        "\nwt: {branch} (child of {parent})\n    cd {}\n",
        shell_path(&dir)
    );
    Ok(())
}

/// What drops the record `w` of a worktree that is not at its path, or keeps it. That
/// record alone: `git worktree prune` would drop every other stale one, with the
/// commits only a moved worktree's HEAD holds.
fn drop_record(w: &git::Worktree) -> String {
    let of = match &w.branch {
        Some(b) => format!("{}'s worktree", git::esc_text(b)),
        None => "a worktree on no branch, with any commit only it holds".to_string(),
    };
    let moved = "if it was moved, `git worktree repair <its new path>` keeps it";
    match w.locked {
        true => {
            format!("and the record of {of} there is locked, as for a disk that is away: {moved}")
        }
        false => format!(
            "`git worktree remove {}` drops the record of {of}, or {moved}",
            shell_path(&w.path)
        ),
    }
}

/// Whether `w` is only a record: git would prune it, and nothing is at its path but
/// perhaps a symlink to nothing. Locked, it may be on a disk that is away.
fn dead(w: &git::Worktree) -> bool {
    // Git's word too: it reads the path from its own record.
    w.held && !w.locked && nothing_at(&w.path)
}

/// Whether `at` leads to nothing. Not `!exists()`: a path 5w may not search is not
/// one with nothing at it.
fn nothing_at(at: &Path) -> bool {
    matches!(fs::metadata(at), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

/// What adding a worktree writes: git's directory for it under `.git/worktrees`, and
/// its own under the worktree root.
fn adding(repo: &Repo, root: &Path) -> [Part; 2] {
    [
        Part::Path(repo.common.join("worktrees")),
        Part::Path(root.to_path_buf()),
    ]
}

/// `wt <cmd> <args>` as run, for a refusal to name.
fn rerun(repo: &Repo, cmd: &str, args: &[String]) -> String {
    writable::command_line(&format!("{} {cmd}", repo.cfg.cmd_wt), args)
}

/// The `wt` arguments that record `parent` as `branch`'s.
pub fn reparenting(branch: &str, parent: &str) -> String {
    format!("reparent {} {}", shell_word(branch), shell_word(parent))
}

/// The branches git config records `branch` as the parent of, there or not.
pub fn children(repo: &Repo, branch: &str) -> Vec<String> {
    git::config_matching(&repo.primary, r"^git-town-branch\..*\.parent$")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(_, parent)| *parent == branch)
        .filter_map(|(key, _)| {
            key.strip_prefix("git-town-branch.")?
                .strip_suffix(".parent")
                .map(String::from)
        })
        .collect()
}

/// The one line for a setting `.git/config` would not take, which a sandbox can mount
/// read-only or another git can hold locked: the `wt` command that records it, run where
/// the file can be written (`writable::config_not_recorded`).
pub fn config_unwritable(repo: &Repo, what: &str, cmd: &str) -> String {
    let cmd = format!("{} {cmd}", repo.cfg.cmd_wt);
    writable::config_not_recorded(&repo.common, what, &cmd)
}

/// Record `parent` as the parent of `branch`: the one lineage edit wt allows after the fact.
/// Refused unless the branch's history holds the parent's tip and the parent's own chain
/// never leads back to the branch.
fn reparent(repo: &Repo, branch: &str, parent: &str) -> Res<()> {
    let p = &repo.primary;
    if !git::branch_exists(p, branch) {
        bail!("branch {branch} does not exist");
    }
    if !crate::config::is_branch_name(parent) {
        bail!("parent {parent:?} is not a branch name 5w takes; name another");
    }
    if !git::branch_exists(p, parent) {
        bail!("parent branch {parent} does not exist");
    }
    if branch == repo.trunk {
        bail!("{branch} is the trunk and has no parent");
    }
    if branch == parent {
        bail!("{branch} cannot be its own parent");
    }
    if !git::is_ancestor(p, parent, branch) {
        bail!(
            "{parent} is not an ancestor of {branch}; rebase {branch} onto it first or pick the branch it sits on"
        );
    }
    let mut cur = parent.to_string();
    for _ in 0..1000 {
        let Some(up) = git::parent_of(p, &cur) else {
            break;
        };
        if up == branch {
            bail!("{parent} is stacked on {branch}; that would make a cycle");
        }
        cur = up;
    }
    let was = git::parent_of(p, branch);
    if was.as_deref() == Some(parent) {
        println!("wt: {branch} already has {parent} as its parent");
        return Ok(());
    }
    git::config_set(p, &format!("git-town-branch.{branch}.parent"), parent).map_err(|_| {
        let what = format!("{branch}'s parent");
        config_unwritable(repo, &what, &reparenting(branch, parent))
    })?;
    println!(
        "wt: {branch} (child of {parent}, was {})",
        was.as_deref().unwrap_or("unrecorded")
    );
    Ok(())
}

fn add(repo: &Repo, rest: &[String]) -> Res<()> {
    let (branch, seen, _) = flags(repo, "add", rest, &["--install"])?;
    let branch = branch.ok_or("usage: 5w wt add <branch> [--install]")?;
    add_worktree(repo, &branch, seen.iter().any(|s| s == "--install"))
}

pub fn add_worktree(repo: &Repo, branch: &str, do_install: bool) -> Res<()> {
    shippable_name(repo, branch)?;
    if !git::branch_exists(&repo.primary, branch) {
        bail!("no such branch: {branch}");
    }
    if let Some(p) = git::worktree_of(&repo.primary, branch)? {
        bail!("{branch} already has a worktree at {}", p.display());
    }
    checked_patterns(repo)?;
    let root = repo.wt_root()?;
    let dir = root.join(slug(branch));
    if dir.exists() {
        bail!("{} already exists", dir.display());
    }
    let mut args = vec![branch.to_string()];
    if do_install {
        args.push("--install".into());
    }
    writable::require(repo, &adding(repo, &root), &rerun(repo, "add", &args))?;
    crate::lint::say_note();
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    git::worktree_add(&repo.primary, &dir, branch)?;
    link(repo, &dir)?;
    if do_install {
        install_or_note(repo, &dir)?;
    }
    print!("\nwt: cd {}\n", shell_path(&dir));
    Ok(())
}

fn tilde(path: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let p = path.display().to_string();
    match p.strip_prefix(&home) {
        Some(rest) if !home.is_empty() && (rest.is_empty() || rest.starts_with('/')) => {
            format!("~{rest}")
        }
        _ => p,
    }
}

fn ls(repo: &Repo) -> Res<()> {
    for w in git::worktrees(&repo.primary)? {
        let p = tilde(&w.path);
        match &w.branch {
            Some(b) => {
                let parent = git::parent_of(&repo.primary, b).unwrap_or("-".into());
                println!("{b:<32} {p:<40} parent: {parent}");
            }
            None => println!("{:<32} {p}", "(detached)"),
        }
    }
    for n in stack_notes(repo) {
        println!("note: {n}");
    }
    Ok(())
}

/// Branches stacked on another unshipped branch while recording the trunk as
/// their parent: their commits include that branch's tip. Ship would then take
/// the child for bottom-of-stack, and compare its review against the trunk with
/// the parent's change in it. Nearest such branch named; errors mean no note.
///
/// Both sides must be stack branches (a recorded parent), so a backup made with
/// `git branch` is never named, nor flagged; a branch recorded anywhere below the
/// flagged one is its child, not its parent. Three git processes whatever the
/// number of branches: refs, config, and one walk of every unshipped commit.
pub fn stack_notes(repo: &Repo) -> Vec<String> {
    use std::collections::{HashMap, HashSet};
    let p = &repo.primary;
    let trunk = &repo.trunk;
    let Some(refs) = git::branch_tips(p) else {
        return Vec::new();
    };
    let tips: HashMap<&str, &str> = refs
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter_map(|(sha, r)| Some((r.strip_prefix("refs/heads/")?, sha)))
        .collect();
    if !tips.contains_key(trunk.as_str()) {
        return Vec::new();
    }
    let config = git::config_matching(
        p,
        r"^git-town(-branch\..*\.(parent|branchtype)|\.perennial-branches)$",
    )
    .unwrap_or_default();
    let mut parent: HashMap<&str, &str> = HashMap::new();
    let mut perennial: HashSet<&str> = repo.cfg.perennial.iter().map(|s| s.as_str()).collect();
    for (key, val) in config.lines().filter_map(|l| l.split_once(' ')) {
        if key == "git-town.perennial-branches" {
            perennial.extend(val.split_whitespace());
        } else if let Some(b) = key.strip_prefix("git-town-branch.") {
            if let Some(b) = b.strip_suffix(".parent") {
                parent.insert(b, val);
            } else if let Some(b) = b.strip_suffix(".branchtype")
                && val == "perennial"
            {
                perennial.insert(b);
            }
        }
    }
    // Every commit on a branch and not on the trunk, with its parents.
    let walk = git::tips_outside(p, &format!("refs/heads/{trunk}")).unwrap_or_default();
    let graph: HashMap<&str, Vec<&str>> = walk
        .lines()
        .filter_map(|l| {
            let mut it = l.split(' ');
            Some((it.next()?, it.collect()))
        })
        .collect();
    let reach = |tip: &str| -> HashSet<&str> {
        let mut seen = HashSet::new();
        let mut todo = vec![tip];
        while let Some(c) = todo.pop() {
            if let Some((c, ps)) = graph.get_key_value(c)
                && seen.insert(*c)
            {
                todo.extend(ps);
            }
        }
        seen
    };
    // Is `b` recorded anywhere up `o`'s chain of parents?
    let below = |o: &str, b: &str| {
        let mut cur = o;
        for _ in 0..=parent.len() {
            match parent.get(cur) {
                Some(&up) if up == b => return true,
                Some(&up) => cur = up,
                None => break,
            }
        }
        false
    };
    let stacked = |b: &str| b != trunk && !perennial.contains(b) && parent.contains_key(b);
    let mut names: Vec<&str> = tips.keys().copied().collect();
    names.sort();
    let mut at: HashMap<&str, Vec<&str>> = HashMap::new();
    for &b in &names {
        at.entry(tips[b]).or_default().push(b);
    }
    let mut notes = Vec::new();
    for &b in &names {
        let tip = tips[b];
        if !stacked(b) || parent[b] != trunk || !graph.contains_key(tip) {
            continue;
        }
        let nearest = reach(tip)
            .into_iter()
            .filter(|c| *c != tip)
            .flat_map(|c| at.get(c).into_iter().flatten().copied())
            .filter(|&o| o != b && stacked(o) && !below(o, b))
            .max_by_key(|&o| (reach(tips[o]).len(), std::cmp::Reverse(o)));
        if let Some(o) = nearest {
            notes.push(format!(
                "{b} holds {o}'s unshipped commits but records {trunk} as its parent — {}",
                crate::writable::config_fix(
                    repo,
                    &format!(
                        "git config {} {}",
                        shell_word(&format!("git-town-branch.{b}.parent")),
                        shell_word(o)
                    )
                )
            ));
        }
    }
    notes
}

/// Branches safe to drop: no commits past the recorded parent (else the trunk), no
/// task in the queue or archive naming them, not the trunk or perennial, not checked
/// out in the primary, and a worktree — if any — clean, unlocked and without
/// ignored files ship would refuse to delete. Every candidate is checked before
/// anything is removed; a refusal on one removes none.
fn prune(repo: &Repo, yes: bool) -> Res<()> {
    use std::collections::{BTreeMap, BTreeSet};
    let p = &repo.primary;
    let mut named = BTreeSet::new();
    let mut open = BTreeSet::new();
    for text in [
        repo.load()?,
        repo.committed()?.unwrap_or_default(),
        repo.load_archive()?,
        repo.committed_file(&repo.cfg.archive)?.unwrap_or_default(),
    ] {
        for t in crate::queue::parse(&text) {
            // A worker's branch exists from `wt new`, but the task names it only at
            // submit: keep `<any area>/task-<id>` for every task not closed, since
            // the area may have changed since the branch was made.
            if t.state != crate::queue::State::Done {
                open.insert(format!("task-{}", t.id));
            }
            named.extend(t.branch);
        }
    }
    // A submitted branch is named by its review ref, not by the row: a review in
    // flight is no less a reason to keep the branch (`review`).
    named.extend(
        crate::review::latest(repo)
            .into_values()
            .filter_map(|e| e.branch),
    );
    let busy = busy_branches(repo)?;
    // Hardened, a root 5w refuses locates no worktree as 5w's: each is kept, and
    // branches with none still go. Said on stderr, failing the run if a worktree was
    // kept for it, so a scheduled `prune --yes` notices.
    let (roots, refused) = match repo.wt_roots_to_read() {
        Ok(roots) => {
            let real = |r: PathBuf| fs::canonicalize(&r).unwrap_or(r);
            (Some(roots.into_iter().map(real).collect::<Vec<_>>()), None)
        }
        Err(e) => (None, Some(e)),
    };
    let key = repo.wt_root_named().1.unwrap_or("the default");
    const ROOT_REFUSED: &str = "the worktree root is refused";
    let wts = git::worktrees(p)?;
    let primary = fs::canonicalize(p).unwrap_or(p.clone());
    let cwd = fs::canonicalize(&repo.cwd).unwrap_or(repo.cwd.clone());
    let branches: Vec<String> = git::branch_refs(p)?
        .lines()
        .filter_map(|r| r.strip_prefix("refs/heads/"))
        .map(String::from)
        .collect();
    let parents: BTreeMap<&str, String> = branches
        .iter()
        .map(|b| {
            (
                b.as_str(),
                git::parent_of(p, b).unwrap_or(repo.trunk.clone()),
            )
        })
        .collect();

    // (branch, tip, worktree) that may go; (branch, reason) that could but may not.
    let mut go: Vec<(String, String, Option<PathBuf>)> = Vec::new();
    let mut kept: Vec<(String, String)> = Vec::new();
    let worktrees_writable =
        writable::unwritable(repo, &[Part::Path(repo.common.join("worktrees"))]).is_none();
    for b in &branches {
        let parent = &parents[b.as_str()];
        if *b == repo.trunk
            || repo.is_perennial(b)
            || named.contains(b)
            || open.contains(b.rsplit('/').next().unwrap_or(b))
            || parent == b
            || !git::branch_exists(p, parent)
        {
            continue;
        }
        let Some(tip) = git::rev(p, &format!("refs/heads/{b}")) else {
            continue;
        };
        let range = format!("refs/heads/{parent}..refs/heads/{b}");
        if git::count_opt(p, &range).as_deref() != Some("0") {
            continue;
        }
        if busy.contains_key(b) {
            kept.push((b.clone(), "a rebase or bisect is in progress on it".into()));
            continue;
        }
        let Some(w) = wts.iter().find(|w| w.branch.as_deref() == Some(b)) else {
            go.push((b.clone(), tip, None));
            continue;
        };
        let dir = fs::canonicalize(&w.path).unwrap_or(w.path.clone());
        if dir == primary {
            continue;
        }
        let why = match &roots {
            None => ROOT_REFUSED.to_string(),
            Some(all) if !all.iter().any(|r| dir.starts_with(r)) => {
                format!("worktree outside the worktree root ({key})")
            }
            _ if w.held => "worktree is locked or missing — `git worktree list`".to_string(),
            _ if cwd.starts_with(&dir) => {
                "you are in its worktree — run from elsewhere".to_string()
            }
            // What stops this worktree's removal alone (a mount inside it, a
            // directory that cannot be written) keeps this branch, not the run.
            // Asked only where `.git/worktrees` takes a write: a read-only
            // mount over it makes each worktree's own directory read-only too,
            // and that is the whole run's refusal (below), not every branch's.
            _ => worktree_blocker(repo, &w.path)
                .or_else(|| {
                    worktrees_writable
                        .then(|| writable::removal_blocker(&w.path))
                        .flatten()
                        .map(|why| why.clause())
                })
                .unwrap_or_default(),
        };
        if why.is_empty() {
            go.push((b.clone(), tip, Some(w.path.clone())));
        } else {
            kept.push((b.clone(), why));
        }
    }
    // A branch stays while a branch that stays records it as parent.
    loop {
        let going: BTreeSet<&str> = go.iter().map(|g| g.0.as_str()).collect();
        let child = |b: &str| {
            parents
                .iter()
                .find(|(c, par)| par.as_str() == b && !going.contains(*c))
                .map(|(c, _)| c.to_string())
        };
        let Some(i) = go.iter().position(|g| child(&g.0).is_some()) else {
            break;
        };
        let c = child(&go[i].0).unwrap_or_default();
        let (b, _, _) = go.remove(i);
        kept.push((b, format!("parent of {c}")));
    }
    kept.sort();
    let held = kept.iter().filter(|k| k.1 == ROOT_REFUSED).count();
    let finish = || match &refused {
        Some(e) if held > 0 => Err(format!(
            "wt prune kept {held} worktree{}: {e}",
            if held == 1 { "" } else { "s" }
        )),
        Some(e) => {
            eprintln!("wt prune: {e}");
            Ok(())
        }
        None => Ok(()),
    };
    // Children before their parents, so a stopped run never leaves a branch whose
    // recorded parent is gone.
    let mut ordered = Vec::with_capacity(go.len());
    while !go.is_empty() {
        let i = (0..go.len())
            .find(|&i| !go.iter().any(|g| parents[g.0.as_str()] == go[i].0))
            .unwrap_or(0);
        ordered.push(go.remove(i));
    }
    let go = ordered;

    let at = |w: &Option<PathBuf>| w.as_deref().map(tilde).unwrap_or("(no worktree)".into());
    if !yes {
        for (b, _, w) in &go {
            println!("remove {b} {}", at(w));
        }
    }
    for (b, why) in &kept {
        println!("kept {b} — {why}");
    }
    if go.is_empty() {
        println!("wt prune: nothing to remove");
        return finish();
    }
    if !yes {
        println!(
            "wt prune: {} to remove — `5w wt prune --yes` removes them",
            go.len()
        );
        return finish();
    }
    // Only a branch with a worktree needs more than its refs; asked of each before
    // the first goes. What is its own was asked above: here, `.git/worktrees`.
    let removals: Vec<Part> = go
        .iter()
        .filter_map(|(_, _, w)| w.clone().map(Part::Removal))
        .collect();
    writable::require(repo, &removals, &rerun(repo, "prune", &["--yes".into()]))?;
    crate::lint::say_note();
    let mut passed = 0;
    for (b, tip, w) in &go {
        // Checked again at the moment of removal: anything that changed since the
        // scan stops the run, and children went first, so no parent is left dangling.
        let moved = git::rev(p, &format!("refs/heads/{b}")).as_deref() != Some(tip.as_str());
        let why = if moved {
            Some("its branch moved".to_string())
        } else if busy_branches(repo)?.contains_key(b) {
            Some("a rebase or bisect started on it".to_string())
        } else {
            w.as_deref().and_then(|d| worktree_blocker(repo, d))
        };
        if let Some(why) = why {
            bail!("{b} changed since it was checked ({why}); stopped, nothing more removed");
        }
        if let Some(dir) = w {
            let subs = submodules_to_drop(dir, b, false)?;
            passed += git::placeholders(dir);
            drop_submodules(dir, &subs)?;
            unlink(repo, dir)?;
            git::worktree_remove(p, dir)?;
        }
        // Deleted only if the branch still points where it was checked.
        git::delete_branch_at(p, b, tip)?;
        git::config_remove_section(p, &format!("git-town-branch.{b}"));
        println!("removed {b} {}", at(w));
    }
    if let Some(s) = git::say_placeholders(passed) {
        println!("wt prune: {s} went with the worktrees, empty");
    }
    println!("wt prune: removed {} branch(es)", go.len());
    finish()
}

/// Why a worktree may not be removed: changes git lists, or ignored files ship would
/// refuse to delete.
fn worktree_blocker(repo: &Repo, dir: &Path) -> Option<String> {
    if git::dirty(dir).unwrap_or(true) {
        return Some(format!("uncommitted or untracked files in {}", tilde(dir)));
    }
    match git::submodules(dir).and_then(|s| submodule_blocker(&s, false)) {
        Err(e) => return Some(e),
        Ok(Some((path, why))) => return Some(format!("submodule {path} has {why}")),
        Ok(None) => {}
    }
    match crate::ship::embedded_repos(repo, dir) {
        Err(e) => return Some(e),
        Ok(n) if !n.is_empty() => {
            return Some(crate::ship::say_embedded(&n).0);
        }
        Ok(_) => {}
    }
    match crate::ship::ignored_files(repo, dir) {
        Err(e) => Some(e),
        Ok(f) if f.is_empty() => None,
        Ok(f) => Some(format!(
            "ignored files: {}{} — move them or add to worktrees.disposable",
            f.iter().take(5).cloned().collect::<Vec<_>>().join(", "),
            if f.len() > 5 {
                format!(" (+{} more)", f.len() - 5)
            } else {
                String::new()
            }
        )),
    }
}

/// A rebase or bisect holding a branch: the worktree it runs in, that
/// worktree's admin directory, and `rebase` or `bisect`.
pub struct Busy {
    pub dir: PathBuf,
    pub admin: PathBuf,
    pub op: &'static str,
}

/// Refuse to go on while one of `ops` (`rebase`, `bisect`) is at work on `branch` in
/// any worktree: `then` is what to do once it is over. Moving the ref under a rebase
/// keeps it from finishing (git writes it only where the rebase found it); a bisect
/// writes none, but deleting the branch takes what it returns to.
pub fn refuse_busy(repo: &Repo, branch: &str, ops: &[&str], then: &str) -> Res<()> {
    let busy = busy_branches(repo)?;
    let Some(Busy { dir, admin, op }) = busy.get(branch).filter(|b| ops.contains(&b.op)) else {
        return Ok(());
    };
    let (name, branch) = (branch, git::esc_text(branch));
    let at = git::esc_path(dir);
    // Nothing can be finished in a directory that is gone, only pruned.
    if !dir.exists() {
        let unlock = match admin.join("locked").exists() {
            true => format!("`git worktree unlock {}` then ", shell_path(dir)),
            false => String::new(),
        };
        bail!(
            "{branch} is mid-{op} in {at}, which is gone (if it was moved, git worktree repair <its new path> keeps the {op}); {unlock}`git worktree prune` to drop that {op}, then {then}"
        );
    }
    // Its `.git` file alone can be written again; a prune would drop the
    // operation and the commits made in it.
    let repair = match *dir == repo.primary || dir.join(".git").exists() {
        true => "",
        false => "its .git file is gone: `git worktree repair`, then ",
    };
    // Its ref moved all the same (by hand, by a 5w before #236, in a race): the
    // rebase cannot finish, and an abort would put the ref back where it began.
    let moved = ["rebase-merge", "rebase-apply"].iter().find_map(|d| {
        let read = |f: &str| crate::util::read_nofollow(&admin.join(d).join(f)).ok();
        let began = read("orig-head")?.trim().to_string();
        let own = read("head-name")?.trim() == format!("refs/heads/{name}");
        let now = git::rev(&repo.primary, &format!("refs/heads/{name}"))?;
        (own && *op == "rebase" && now != began).then_some(now)
    });
    if let Some(now) = moved {
        bail!(
            "{branch} is mid-rebase in {at} and has moved since that began, so it cannot finish; {repair}`git rebase --quit` there ends it and leaves {branch} at {} (`--abort` would take it back), then {then}",
            crate::util::short(&now)
        );
    }
    // Where 5w can do it for a caller whose git cannot write there, name that:
    // only for the branch the rebase is of, in a worktree those commands act in.
    // One another branch's `--update-refs` is to move, or in a worktree of the
    // owner's, they would refuse.
    let own = ["rebase-merge", "rebase-apply"].iter().any(|d| {
        crate::util::read_nofollow(&admin.join(d).join("head-name"))
            .is_ok_and(|h| h.trim() == format!("refs/heads/{name}"))
    });
    let how = match *op {
        "bisect" => "`git bisect reset`".to_string(),
        _ if own && crate::rebase::acts_in(repo, name, dir) => {
            let (w, b) = (&repo.cfg.cmd_wt, shell_word(name));
            format!("`{w} rebase {b} --continue` or `{w} rebase {b} --abort`")
        }
        _ => "`git rebase --continue` or `git rebase --abort`".to_string(),
    };
    bail!("{branch} is mid-{op} in {at}; {repair}finish or abort it there ({how}), then {then}");
}

/// Branches a rebase or bisect in any worktree is working on, those a
/// `rebase --update-refs` is to rewrite at its end included. Their worktree shows
/// detached meanwhile, or never held them, so they would otherwise look free.
pub fn busy_branches(repo: &Repo) -> Res<std::collections::BTreeMap<String, Busy>> {
    let common = PathBuf::from(git::common_dir(&repo.primary)?);
    let mut dirs = vec![common.clone()];
    if let Ok(rd) = fs::read_dir(common.join("worktrees")) {
        dirs.extend(rd.flatten().map(|e| e.path()));
    }
    use std::collections::btree_map::Entry;
    let mut v = std::collections::BTreeMap::<String, Busy>::new();
    for d in &dirs {
        // The caller may write the git dir: no link followed, no FIFO waited on.
        let read = |f: &str| crate::util::read_nofollow(&d.join(f)).ok();
        let mut held = Vec::new();
        for (f, op) in [
            ("rebase-merge/head-name", "rebase"),
            ("rebase-apply/head-name", "rebase"),
            ("BISECT_START", "bisect"),
        ] {
            if let Some(s) = read(f) {
                let s = s.trim();
                held.push((s.strip_prefix("refs/heads/").unwrap_or(s).to_string(), op));
            }
        }
        // Three lines an entry: the ref, then two object ids.
        if let Some(s) = read("rebase-merge/update-refs") {
            held.extend(
                s.lines()
                    .filter_map(|l| l.strip_prefix("refs/heads/"))
                    .map(|b| (b.to_string(), "rebase")),
            );
        }
        for (b, op) in held {
            // A linked worktree's admin directory names its `.git` file, maybe
            // relative to itself.
            let dir = match *d == common {
                true => repo.primary.clone(),
                false => read("gitdir")
                    .and_then(|g| {
                        git::lexical(&d.join(g.trim()))
                            .parent()
                            .map(Path::to_path_buf)
                    })
                    .unwrap_or_else(|| d.clone()),
            };
            let new = Busy {
                dir,
                admin: d.clone(),
                op,
            };
            // A rebase writes the branch where a bisect only returns to it: of the
            // two, in two worktrees, the rebase is the one to know of.
            match v.entry(b) {
                Entry::Occupied(mut e) if e.get().op == "bisect" => {
                    e.insert(new);
                }
                Entry::Occupied(_) => {}
                Entry::Vacant(e) => {
                    e.insert(new);
                }
            }
        }
    }
    Ok(v)
}

// --- links ------------------------------------------------------------------------------

fn glob_match(pat: &[u8], s: &[u8]) -> bool {
    match (pat.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => glob_match(&pat[1..], s) || (!s.is_empty() && glob_match(pat, &s[1..])),
        (Some(b'?'), Some(_)) => glob_match(&pat[1..], &s[1..]),
        (Some(p), Some(c)) if p == c => glob_match(&pat[1..], &s[1..]),
        _ => false,
    }
}

/// Whether `pattern` climbs out of where it is expanded: a `..` component
/// (`checked_patterns` refuses it; `expand` matches nothing for it).
fn climbs(pattern: &str) -> bool {
    pattern.split('/').any(|c| c == "..")
}

/// Expand a relative path pattern against `root`, component by component. A
/// leading `/` anchors it at `root`, as in `.gitignore`. Hardened, a directory
/// that resolves outside `root` (a symlink in the checkout) is not looked into:
/// an unsandboxed 5w listing it would show the caller names its sandbox hides.
fn expand(root: &Path, pattern: &str) -> Vec<PathBuf> {
    if climbs(pattern) {
        return Vec::new();
    }
    let real_root = git::hardened().and_then(|_| fs::canonicalize(root).ok());
    let mut paths = vec![PathBuf::new()];
    for comp in pattern.split('/').filter(|c| !c.is_empty()) {
        let mut next = Vec::new();
        for rel in &paths {
            if let Some(real_root) = &real_root
                && !rel.as_os_str().is_empty()
                && !fs::canonicalize(root.join(rel)).is_ok_and(|r| r.starts_with(real_root))
            {
                eprintln!(
                    "wt: not looking into {}: it leads out of the checkout",
                    git::esc_path(rel)
                );
                continue;
            }
            if comp.contains(['*', '?']) {
                let Ok(rd) = fs::read_dir(root.join(rel)) else {
                    continue;
                };
                let mut names: Vec<String> = rd
                    .filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect();
                names.sort();
                for n in names {
                    if (!n.starts_with('.') || comp.starts_with('.'))
                        && glob_match(comp.as_bytes(), n.as_bytes())
                    {
                        next.push(rel.join(n));
                    }
                }
            } else {
                let p = rel.join(comp);
                if root.join(&p).symlink_metadata().is_ok() {
                    next.push(p);
                }
            }
        }
        paths = next;
    }
    paths.retain(|p| !p.as_os_str().is_empty());
    paths
}

/// Whether `path` (repository-relative) is one `.worktree-links` lists, matched
/// component by component as `expand` does.
pub fn is_link_path(repo: &Repo, path: &str) -> bool {
    let comps: Vec<&str> = path.split('/').collect();
    patterns(repo).iter().any(|pat| {
        let pc: Vec<&str> = pat.split('/').filter(|c| !c.is_empty()).collect();
        pc.len() == comps.len()
            && pc
                .iter()
                .zip(&comps)
                .all(|(p, c)| glob_match(p.as_bytes(), c.as_bytes()))
    })
}

/// The link list: `worktrees.links_file` in the primary checkout, or, hardened
/// (`git::hardened`), only the owner's `5w.link` values — the caller edits the
/// checkout's file.
fn patterns(repo: &Repo) -> Vec<String> {
    let s = match git::hardened() {
        Some(_) => git::config_all(&repo.primary, "5w.link"),
        // Only a regular file in real directories: each line comes back as
        // `no match for <line>`, so a link here would print what it points at.
        None => crate::util::read_in(
            &repo.primary,
            &repo.cfg.links_file,
            crate::util::SMALL_CAP,
            Some(&repo.trunk),
        )
        .unwrap_or_else(|e| {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| eprintln!("wt: no links: {e}"));
            None
        }),
    };
    s.as_deref().map(pattern_lines).unwrap_or_default()
}

/// `patterns`, refused in one line when one has a `..` component: a link is
/// made at the pattern's path inside the worktree, and from the same path in
/// the primary, so `..` would reach past both.
fn checked_patterns(repo: &Repo) -> Res<Vec<String>> {
    let pats = patterns(repo);
    if let Some(p) = pats.iter().find(|p| climbs(p)) {
        let fix = match git::hardened() {
            Some(_) => "remove it from git config (`git config --get-all 5w.link`)".to_string(),
            None => format!("remove it from {}", git::esc_text(&repo.cfg.links_file)),
        };
        bail!(
            "link pattern {} has a `..` component; patterns name paths inside the checkout: {fix}",
            git::esc_text(p)
        );
    }
    Ok(pats)
}

/// The worktree directory `dest`, a real path, held open: what is made or
/// removed in it stays in it, though its path be swapped for a symlink after.
fn open_worktree(dest: &Path) -> Res<Dir> {
    Dir::open(dest).map_err(|e| {
        format!(
            "{}: {}; 5w goes there through no symlink — run again once it is a real directory",
            git::esc_path(dest),
            git::esc_text(&e.to_string())
        )
    })
}

/// The patterns a link list holds: its lines, trimmed, but blank ones and `#` comments.
fn pattern_lines(s: &str) -> Vec<String> {
    s.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(String::from)
        .collect()
}

/// Symlink into the worktree `dest` (`linkable`) what the link patterns match
/// in the primary, each at its own path. Nothing is written through a symlink
/// in the worktree, and anything already at a link's path is left alone.
pub fn link(repo: &Repo, dest: &Path) -> Res<usize> {
    let dest = linkable(repo, dest, "link")?;
    let top = open_worktree(&dest)?;
    let pats = checked_patterns(repo)?;
    crate::lint::say_note();
    let (mut n, mut present) = (0, 0);
    let mut exposed = Vec::new();
    for pat in pats {
        let found = expand(&repo.primary, &pat);
        if found.is_empty() {
            eprintln!("wt: no match for {}", crate::util::shown(&pat, 120));
        }
        for rel in found {
            let src = repo.primary.join(&rel);
            let failed = |e: std::io::Error| {
                format!(
                    "link {}: {}",
                    git::esc_path(&dest.join(&rel)),
                    git::esc_text(&e.to_string())
                )
            };
            let Some(name) = rel.file_name() else {
                continue;
            };
            let dir = match top.above(&rel, true).map_err(failed)? {
                Above::Open(dir) => dir,
                // An earlier pattern linked the directory itself: already present.
                Above::Blocked(at) if link_at(&top, &at) == Some(repo.primary.join(&at)) => {
                    present += 1;
                    continue;
                }
                Above::Blocked(at) => {
                    eprintln!(
                        "wt: not linking {}: {} in the worktree is a symlink or a file, which 5w does not write through",
                        git::esc_path(&rel),
                        git::esc_path(&at)
                    );
                    continue;
                }
                Above::Missing => {
                    return Err(failed(std::io::ErrorKind::NotFound.into()));
                }
            };
            // A symlink already there (never followed: `symlink` makes the
            // name itself), or a real file the glob happened to match
            // (tracked content): leave either alone.
            match dir.symlink(&src, name) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    present += 1;
                    continue;
                }
                Err(e) => return Err(failed(e)),
            }
            n += 1;
            if let Some(r) = rel.to_str()
                && !git::is_ignored(&dest, r)
            {
                exposed.push(r.to_string());
            }
        }
    }
    if !exposed.is_empty() {
        let more = match exposed.len() {
            k if k > 3 => format!(" (+{} more)", k - 3),
            _ => String::new(),
        };
        eprintln!(
            "wt: linked but not gitignored: {}{more} — add to .gitignore, or `git add -A` commits local symlinks (ship refuses them)",
            exposed
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if n + present > 0 {
        println!(
            "wt: linked {n} artifact(s){}",
            if present > 0 {
                format!(", {present} already present")
            } else {
                String::new()
            }
        );
    }
    Ok(n)
}

/// Where the symlink at `rel` in `top` points, no symlink followed on the way.
fn link_at(top: &Dir, rel: &Path) -> Option<PathBuf> {
    match top.above(rel, false).ok()? {
        Above::Open(dir) => dir.read_link(rel.file_name()?).ok(),
        _ => None,
    }
}

/// Remove only the links that point into the primary — never anything real.
fn unlink(repo: &Repo, dest: &Path) -> Res<usize> {
    // Held by its real path, and only if git records a worktree there.
    let real = fs::canonicalize(dest)
        .map_err(|e| format!("{}: {}", git::esc_path(dest), git::esc_text(&e.to_string())))?;
    if real != dest
        && !git::worktrees(&repo.primary)?
            .iter()
            .any(|t| t.path == real)
    {
        bail!(
            "{} leads to {}, which is no worktree of this repository; nothing removed — take that symlink away, then run again",
            git::esc_path(dest),
            git::esc_path(&real)
        );
    }
    let top = open_worktree(&real)?;
    crate::lint::say_note();
    let mut n = 0;
    for pat in patterns(repo) {
        for rel in expand(&repo.primary, &pat) {
            let Some(name) = rel.file_name() else {
                continue;
            };
            let Ok(Above::Open(dir)) = top.above(&rel, false) else {
                continue;
            };
            if dir.read_link(name).ok() == Some(repo.primary.join(&rel)) {
                dir.unlink(name).map_err(|e| e.to_string())?;
                n += 1;
            }
        }
    }
    Ok(n)
}

/// The install command and its marker: `worktrees.install` and
/// `worktrees.install_marker`, or, hardened (`git::hardened`), only the owner's
/// `5w.install` and `5w.installMarker` — a committed command is run by whoever
/// next installs.
fn install_settings(repo: &Repo, hardened: bool) -> (Option<String>, Option<String>) {
    match hardened {
        true => {
            let get = |k| git::config(&repo.primary, k).filter(|v| !v.trim().is_empty());
            (get("5w.install"), get("5w.installMarker"))
        }
        false => (repo.cfg.install.clone(), repo.cfg.install_marker.clone()),
    }
}

/// Hardened, the worktree settings the checkout still sets and git config does
/// not: one line naming the `git config` command for each, which the owner runs
/// (the value is not repeated: the checkout's copy is the caller's to write).
pub fn moved_note(repo: &Repo) -> Option<String> {
    let file = git::hardened()?;
    let p = &repo.primary;
    let unset = |k: &str| git::config_all(p, k).is_none_or(|v| v.trim().is_empty());
    let links = crate::util::read_in(p, &repo.cfg.links_file, crate::util::SMALL_CAP, None)
        .ok()
        .flatten()
        .is_some_and(|s| !pattern_lines(&s).is_empty());
    let mut keys = Vec::new();
    let mut fixes = Vec::new();
    for (set, key, git_key, fix) in [
        (
            repo.cfg
                .wt_root
                .as_deref()
                .is_some_and(|r| !r.trim().is_empty()),
            "worktrees.root",
            "5w.worktreeRoot",
            "git config 5w.worktreeRoot <dir>",
        ),
        (
            repo.cfg.install.is_some(),
            "worktrees.install",
            "5w.install",
            "git config 5w.install <command>",
        ),
        (
            repo.cfg.install_marker.is_some(),
            "worktrees.install_marker",
            "5w.installMarker",
            "git config 5w.installMarker <file>",
        ),
        (
            links,
            // The key, never its value: the checkout wrote that.
            "worktrees.links_file",
            "5w.link",
            "git config --add 5w.link <pattern> (a line each)",
        ),
    ] {
        if set && unset(git_key) {
            keys.push(key);
            fixes.push(format!("`{fix}`"));
        }
    }
    if keys.is_empty() {
        return None;
    }
    let (verb, it) = match keys.len() {
        1 => ("is", "it"),
        _ => ("are", "them"),
    };
    Some(format!(
        "{} {verb} not read while {} exists — the owner sets {it} in git config: {}",
        keys.join(", "),
        file.display(),
        fixes.join(", ")
    ))
}

/// Hardened, whether the install may run: the command is the owner's, but it
/// runs the worktree's own scripts (`package.json`, `build.rs`), which the
/// caller writes. It runs when 5w is confined — the repository's `.git/config`
/// is on a read-only bind mount (`writable::confined`), which a caller who
/// owns `.git` cannot fake and whose sandbox it cannot leave behind — or when
/// stdin and stdout are both terminals, a person's. Else the one line saying
/// where to run it, which needs no write under `.git`. Without the allowlist,
/// never refused.
fn install_refused(repo: &Repo, dest: &Path) -> Option<String> {
    use std::io::IsTerminal;
    git::hardened()?;
    let cfg = repo.common.join("config");
    let person = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if person || writable::confined(&repo.common) {
        return None;
    }
    let dest = repo.cwd.join(dest);
    Some(format!(
        "install not run: 5w is not sandboxed ({} is not on a read-only bind mount) and not at a terminal; run `{} {}` inside the sandbox, or at a terminal",
        cfg.display(),
        rerun(repo, "install", &[]),
        shell_path(&dest)
    ))
}

/// `wt new --install` and `wt add --install`: the worktree is made whatever
/// the install does, so a refused install is a note and the command succeeds.
fn install_or_note(repo: &Repo, dest: &Path) -> Res<()> {
    if let Some(refused) = install(repo, dest)? {
        println!("wt: {refused}");
    }
    Ok(())
}

/// Run the install command in `dest`, or the line refusing it (`install_refused`).
pub fn install(repo: &Repo, dest: &Path) -> Res<Option<String>> {
    let hardened = git::hardened().is_some();
    let (cmd, marker) = install_settings(repo, hardened);
    let Some(cmd) = cmd else {
        match hardened {
            true => println!("wt: no 5w.install in git config, nothing to install"),
            false => println!("wt: no worktrees.install configured, nothing to install"),
        }
        return Ok(None);
    };
    if let Some(refused) = install_refused(repo, dest) {
        return Ok(Some(refused));
    }
    // Checked here too, not by the caller alone: `wt new --install` has run git
    // and made links since the worktree was made.
    let dest = linkable(repo, dest, "install")?;
    let mut dirs = Vec::new();
    match &marker {
        None => dirs.push(dest),
        Some(marker) => {
            let mut stack = vec![(dest, 0)];
            while let Some((d, depth)) = stack.pop() {
                if d.join(marker).is_file() {
                    dirs.push(d.clone());
                }
                if depth >= 2 {
                    continue;
                }
                let Ok(rd) = fs::read_dir(&d) else { continue };
                for e in rd.flatten() {
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    if name == "node_modules" || name.starts_with('.') {
                        continue;
                    }
                    if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                        stack.push((e.path(), depth + 1));
                    }
                }
            }
            dirs.sort();
        }
    }
    if dirs.is_empty() {
        println!("wt: nothing to install");
    }
    crate::lint::say_note();
    for d in dirs {
        print!(
            "wt: {cmd}  (in {})\n",
            crate::out::line(&d.to_string_lossy())
        );
        // By handle: the command runs where the path led when it was opened,
        // which was through no symlink.
        let mut sh = Command::new("sh");
        sh.arg("-c").arg(&cmd);
        open_worktree(&d)?.start_in(&mut sh);
        let st = sh.status().map_err(|e| e.to_string())?;
        if !st.success() {
            bail!("install failed in {}", d.display());
        }
    }
    Ok(None)
}

/// Why a directory where a submodule is not checked out blocks a removal.
pub(crate) const STRAY: &str = "files of its own in a directory git has not checked out";

/// The command that forces a removal, `branch` one shell word in it: a name git
/// takes may hold a backtick or `$(`.
fn force_hint(branch: &str) -> String {
    format!("`5w wt rm {} --force`", shell_word(branch))
}

/// What to do about a `submodule_blocker` reason.
pub(crate) fn blocker_fix(why: &str) -> &'static str {
    if why == STRAY {
        "move or delete them"
    } else {
        "push or clean them"
    }
}

/// The first submodule with uncommitted or untracked files, commits no remote
/// has, or files of its own in a directory git has not checked out, with the
/// reason — none of which `force` asks about. Each is read through the git
/// directory git keeps for it under the worktree's own, never the one its `.git`
/// names; one that cannot be read that way (its history inside the worktree, say)
/// is refused with the fix, `force` or not: `--force` would delete a history that
/// may exist nowhere else.
pub(crate) fn submodule_blocker(
    subs: &[git::Sub],
    force: bool,
) -> Res<Option<(String, &'static str)>> {
    for sub in subs {
        if sub.is_stray() {
            if !force {
                return Ok(Some((sub.path.clone(), STRAY)));
            }
            continue;
        }
        if !sub.has_git_dir() {
            return Err(git::absorb_fix(sub));
        }
        if !force {
            if git::sub_dirty(sub)? {
                return Ok(Some((sub.path.clone(), "uncommitted or untracked files")));
            }
            if git::sub_only_here(sub)? {
                return Ok(Some((sub.path.clone(), "commits no remote has")));
            }
        }
        // Removing the worktree takes the nested submodules' git dirs with it.
        if let Some(found) = submodule_blocker(git::nested(sub)?, force)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// The submodules checked out in `dir`, which go before the worktree can. Unless
/// `force`, a submodule with uncommitted or untracked files, or with commits no
/// remote-tracking ref holds, refuses the lot. Force discards both: the
/// submodule's working files and any such commits (they stay in the object store
/// until git prunes them, but no ref names them) — never a history in a `.git`
/// directory inside the worktree.
fn submodules_to_drop(dir: &Path, branch: &str, force: bool) -> Res<Vec<git::Sub>> {
    let subs = git::submodules(dir)?;
    if let Some((path, why)) = submodule_blocker(&subs, force)? {
        bail!(
            "submodule {} in {} has {why}; {}, or {} to discard them",
            path,
            git::esc_path(dir),
            blocker_fix(why),
            force_hint(branch)
        );
    }
    Ok(subs)
}

/// Take `subs`, checked out in `dir` (`submodules_to_drop`), out of it and drop
/// the worktree's copies of their histories.
///
/// Not `git submodule deinit`: it runs git inside each submodule, in whatever
/// repository that submodule's `.git` names.
fn drop_submodules(dir: &Path, subs: &[git::Sub]) -> Res<()> {
    // A directory git has not checked out goes with the worktree.
    let subs: Vec<_> = subs.iter().filter(|s| !s.is_stray()).collect();
    if subs.is_empty() {
        return Ok(());
    }
    for sub in &subs {
        git::unpopulate(sub)?;
    }
    let modules = git::worktree_git_dir(dir)?.join("modules");
    if modules.exists() {
        std::fs::remove_dir_all(&modules).map_err(|e| format!("{}: {e}", modules.display()))?;
    }
    println!("wt: dropped {} submodule(s)", subs.len());
    Ok(())
}

/// Refuse a locked worktree: git does, but only once its submodules are gone,
/// and after `ship` has landed.
pub fn refuse_locked(dir: &Path) -> Res<()> {
    if git::worktree_git_dir(dir)?.join("locked").exists() {
        bail!(
            "{} is locked; `git worktree unlock {}` first",
            git::esc_path(dir),
            shell_path(dir)
        );
    }
    Ok(())
}

/// Remove `branch`'s worktree. `force` discards what is uncommitted there, and
/// `discard_ignored` a gitignored repository nested in it, commits and all.
pub fn remove(repo: &Repo, branch: &str, force: bool, discard_ignored: bool) -> Res<()> {
    if repo.is_perennial(branch) {
        bail!("{branch} is perennial — its worktree is not ours to remove");
    }
    let Some(dir) = git::worktree_of(&repo.primary, branch)? else {
        bail!("no worktree for {branch}")
    };
    if dir == repo.primary {
        bail!("{branch} is checked out in the primary worktree");
    }
    // Its folder deleted without git (an agent's worktree cleaned up): nothing in it to
    // lose, so drop just this record; `git worktree prune` would drop every stale one.
    if !dir.exists() {
        git::worktree_remove(&repo.primary, &dir)?;
        println!(
            "wt: {} was already gone; dropped its record (branch {branch} kept)",
            dir.display()
        );
        return Ok(());
    }
    // Ask before stripping links: a refused removal must leave a usable worktree.
    // Git refuses a locked one, but only once its submodules are gone.
    refuse_locked(&dir)?;
    if !force && git::dirty(&dir)? {
        bail!(
            "{} has uncommitted or untracked files; commit or clean them, or {} to discard them",
            git::esc_path(&dir),
            force_hint(branch)
        );
    }
    if !discard_ignored {
        let nested = crate::ship::embedded_repos(repo, &dir)?;
        if !nested.is_empty() {
            let (list, them) = crate::ship::say_embedded(&nested);
            bail!(
                "{} holds the {list}; or {} to discard {them}",
                git::esc_path(&dir),
                force_hint(branch)
            );
        }
    }
    // Git refuses a worktree holding submodules, so they go first — after a check
    // that nothing is lost with them, and before the links are stripped.
    let subs = submodules_to_drop(&dir, branch, force)?;
    let mut args = vec![branch.to_string()];
    if force {
        args.push("--force".into());
    }
    writable::require(
        repo,
        &[Part::Removal(dir.clone())],
        &rerun(repo, "rm", &args),
    )?;
    let passed = git::placeholders(&dir);
    drop_submodules(&dir, &subs)?;
    let n = unlink(repo, &dir)?;
    if n > 0 {
        println!("wt: unlinked {n} artifact(s)");
    }
    git::worktree_remove(&repo.primary, &dir)?;
    println!("wt: removed {} (branch {branch} kept)", dir.display());
    if let Some(s) = git::say_placeholders(passed) {
        println!("wt: {s} went with it, empty");
    }
    Ok(())
}

// --- copies of a branch in the trunk checkout -------------------------------------------

/// One side of a file's change: `(mode, blob)`, or `None` where the file is absent.
type Side = Option<(String, String)>;
type Changes = std::collections::BTreeMap<String, (Side, Side)>;

fn side(mode: &str, sha: &str) -> Side {
    (mode != "000000").then(|| (mode.to_string(), sha.to_string()))
}

/// Parse `git diff --raw -z`: `:old new oldsha newsha status\0path\0` per file.
fn raw_changes(out: &str) -> Changes {
    let mut v = Changes::new();
    let mut it = out.split('\0');
    while let (Some(meta), Some(path)) = (it.next(), it.next()) {
        let f: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        if f.len() < 4 {
            break;
        }
        v.insert(path.to_string(), (side(f[0], f[2]), side(f[1], f[3])));
    }
    v
}

/// What `branch` changes over its merge-base with the trunk: `trunk...branch`.
fn branch_changes(repo: &Repo, branch: &str) -> Res<Changes> {
    let p = &repo.primary;
    let tip = format!("refs/heads/{branch}");
    let mb = git::merge_base(p, &format!("refs/heads/{}", repo.trunk), &tip)?;
    let out = git::raw_diff(p, &mb, Some(&tip))?;
    Ok(raw_changes(&out))
}

/// The checkout's uncommitted changes against HEAD, untracked files included, each
/// working file hashed as `git add` would stage it (and nothing written). An error
/// is any reason the changes cannot be compared or discarded safely.
fn working_changes(dir: &Path) -> Res<Changes> {
    let names = |cached: bool| -> Res<std::collections::HashSet<String>> {
        Ok(git::changed_names_z(dir, cached)?
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect())
    };
    let staged = names(true)?;
    let unstaged = names(false)?;
    if let Some(p) = staged.intersection(&unstaged).next() {
        bail!("{p} is partly staged");
    }
    let raw = git::raw_diff(dir, "HEAD", None)?;
    let mut v = raw_changes(&raw);
    let untracked = git::untracked(dir)?;
    let real = |p: &&str| !p.is_empty() && !git::placeholder(&dir.join(p));
    for p in untracked.split('\0').filter(real) {
        let old = v.remove(p).and_then(|(o, _)| o);
        v.insert(p.to_string(), (old, Some((String::new(), String::new()))));
    }
    // A file that turns into a directory, or back: restoring one side would take
    // whatever else lives under that path with it, ignored files included.
    for p in v.keys() {
        if p.contains(['\u{fffd}', '\n']) {
            bail!("cannot compare the path {p:?}");
        }
        let mut a = p.as_str();
        while let Some((parent, _)) = a.rsplit_once('/') {
            if v.contains_key(parent) {
                bail!("{parent} and {p} both change: a file becomes a directory");
            }
            a = parent;
        }
    }
    // Hash what is on disk now; the index's idea of a working file may be stale.
    let mut plain = Vec::new();
    for (p, (old, new)) in v.iter_mut() {
        if old.as_ref().is_some_and(|o| o.0 == "160000") {
            bail!("{p} is a submodule");
        }
        // Restoring writes through every parent: each must be a real directory.
        let mut a = p.as_str();
        while let Some((parent, _)) = a.rsplit_once('/') {
            if let Ok(m) = fs::symlink_metadata(dir.join(parent))
                && !m.is_dir()
            {
                bail!("{parent} is not a directory on disk");
            }
            a = parent;
        }
        let file = dir.join(p);
        let Some(n) = new else {
            // Deleted as far as git knows, but something git does not list may
            // stand there — an ignored file, or a directory of them.
            if fs::symlink_metadata(&file).is_ok() {
                bail!("{p} is deleted, but something is on disk there");
            }
            continue;
        };
        let meta = fs::symlink_metadata(&file).map_err(|e| format!("{p}: {e}"))?;
        if meta.file_type().is_symlink() {
            let target = fs::read_link(&file).map_err(|e| format!("{p}: {e}"))?;
            let o = git::hash_object_stdin(dir, &target.to_string_lossy())?;
            if !o.ok {
                bail!("cannot hash {p}");
            }
            *n = ("120000".into(), o.stdout.trim().to_string());
        } else if meta.is_file() {
            use std::os::unix::fs::PermissionsExt;
            let mode = if meta.permissions().mode() & 0o111 != 0 {
                "100755"
            } else {
                "100644"
            };
            *n = (mode.into(), String::new());
            if p.starts_with('"') || p.contains('\r') {
                // --stdin-paths would read these as C-quoted or strip the CR.
                let o = git::hash_object(dir, p)?;
                if !o.ok {
                    bail!("cannot hash {p}");
                }
                n.1 = o.stdout.trim().to_string();
            } else {
                plain.push((p.clone(), n));
            }
        } else {
            bail!("{p} is not a file");
        }
    }
    if !plain.is_empty() {
        let list: String = plain.iter().map(|(p, _)| format!("{p}\n")).collect();
        let o = git::hash_object_paths(dir, &list)?;
        let shas: Vec<&str> = o.stdout.lines().collect();
        if !o.ok || shas.len() != plain.len() {
            bail!("cannot hash the changed files");
        }
        for ((_, n), sha) in plain.iter_mut().zip(shas) {
            n.1 = sha.to_string();
        }
    }
    Ok(v)
}

/// Branches whose tips hold every changed path as the checkout does: one git call
/// for all of them, so the full diff runs only for the few that could be a copy.
fn candidates(repo: &Repo, work: &Changes) -> Res<Vec<String>> {
    let branches: Vec<String> = git::branch_refs(&repo.primary)?
        .lines()
        .filter_map(|r| r.strip_prefix("refs/heads/"))
        .filter(|b| *b != repo.trunk)
        .map(String::from)
        .collect();
    // cat-file reads a line each, stripping a trailing CR: such a path is left to
    // the full comparison rather than asked about wrongly.
    let work: Vec<_> = work.iter().filter(|(p, _)| !p.contains('\r')).collect();
    if work.is_empty() {
        return Ok(branches);
    }
    let mut query = String::new();
    for b in &branches {
        for (p, _) in &work {
            query.push_str(&format!("refs/heads/{b}:{p}\n"));
        }
    }
    let o = git::objects_present(&repo.primary, &query)?;
    let lines: Vec<&str> = o.stdout.lines().collect();
    if !o.ok || lines.len() != branches.len() * work.len() {
        bail!("git cat-file --batch-check: {}", o.stderr.trim());
    }
    Ok(branches
        .into_iter()
        .zip(lines.chunks(work.len()))
        .filter(|(_, got)| {
            work.iter()
                .zip(got.iter())
                .all(|((_, (_, new)), g)| match new {
                    Some((_, sha)) => sha == g,
                    None => g.ends_with(" missing"),
                })
        })
        .map(|(b, _)| b)
        .collect())
}

/// Branches whose whole diff the trunk checkout holds uncommitted, exactly — with
/// the checkout. Such a copy blocks shipping the branch and is safe to discard.
/// Anything that stops the comparison means no copy: doctor must never fail on it.
fn copies(repo: &Repo) -> Option<(PathBuf, Vec<String>)> {
    let dir = repo.trunk_checkout().ok()??;
    if !git::dirty(&dir).ok()? {
        return None;
    }
    let work = working_changes(&dir).ok()?;
    if work.is_empty() {
        return None;
    }
    let found = candidates(repo, &work)
        .ok()?
        .into_iter()
        .filter(|b| branch_changes(repo, b).is_ok_and(|c| c == work))
        .collect();
    Some((dir, found))
}

/// Doctor's notes: each branch the trunk checkout holds an uncommitted copy of.
pub fn copy_notes(repo: &Repo) -> Vec<String> {
    let Some((dir, found)) = copies(repo) else {
        return Vec::new();
    };
    found
        .iter()
        .map(|b| {
            format!(
                "{} holds {b}'s diff uncommitted, exactly — `5w wt discard-copy {}` discards it",
                dir.display(),
                shell_word(b)
            )
        })
        .collect()
}

fn discard_copy(repo: &Repo, branch: &str) -> Res<()> {
    if branch == repo.trunk || !git::branch_exists(&repo.primary, branch) {
        bail!("no branch {branch} other than the trunk (see: git branch)");
    }
    let Some(dir) = repo.trunk_checkout()? else {
        bail!(
            "no worktree has {} checked out; nothing to discard",
            repo.trunk
        )
    };
    let work = working_changes(&dir).map_err(|e| {
        format!(
            "{}: {e}; nothing discarded — `git -C {} status` to see it",
            dir.display(),
            shell_path(&dir)
        )
    })?;
    if work.is_empty() {
        bail!(
            "{} has no uncommitted changes; nothing to discard",
            dir.display()
        );
    }
    if work != branch_changes(repo, branch)? {
        bail!(
            "{}'s uncommitted changes are not exactly {branch}'s diff; nothing discarded — compare `git -C {} diff HEAD` with `git diff {}`",
            dir.display(),
            shell_path(&dir),
            shell_word(&format!("{}...{branch}", repo.trunk))
        );
    }
    // Everything is checked above; from here on only the compared paths change.
    crate::lint::say_note();
    let env = [("GIT_LITERAL_PATHSPECS", "1")];
    let tracked: Vec<&str> = (work.iter())
        .filter(|(_, (old, _))| old.is_some())
        .map(|(p, _)| p.as_str())
        .collect();
    let added: Vec<&str> = (work.iter())
        .filter(|(_, (old, _))| old.is_none())
        .map(|(p, _)| p.as_str())
        .collect();
    if !added.is_empty() {
        let o = git::unstage(&dir, &added, &env)?;
        if !o.ok {
            bail!("git rm --cached: {}", o.stderr.trim());
        }
    }
    if !tracked.is_empty() {
        let o = git::restore_from_head(&dir, &tracked, &env)?;
        if !o.ok {
            bail!("git restore: {}", o.stderr.trim());
        }
    }
    for p in added {
        let file = dir.join(p);
        fs::remove_file(&file).map_err(|e| format!("{p}: {e}"))?;
        // Directories the branch added go with their last file.
        let mut d = file.parent();
        while let Some(parent) = d {
            if parent == dir || fs::remove_dir(parent).is_err() {
                break;
            }
            d = parent.parent();
        }
    }
    println!(
        "wt: discarded {} file(s) in {} — the uncommitted copy of {branch}; the branch is untouched",
        work.len(),
        dir.display()
    );
    Ok(())
}

fn setup(repo: &Repo) -> Res<()> {
    // Stopped before the hook goes in: what follows it is setup's whole job.
    writable::require(repo, &[Part::Config], &rerun(repo, "setup", &[]))?;
    crate::lint::say_note();
    let p = &repo.primary;
    if let Err(e) = crate::lint::hook(repo, &["install".to_string()]) {
        println!("wt: pre-commit hook not installed: {e}");
    }
    // Writing these is setup's whole job, so a read-only `.git/config` refuses it.
    let set = |k: &str, v: &str| {
        git::config_set(p, k, v).map_err(|_| config_unwritable(repo, "git settings", "setup"))
    };
    // Keeps a stack consistent even when rebasing by hand.
    set("rebase.updateRefs", "true")?;
    if git::has_git_town() {
        set("git-town.main-branch", &repo.trunk)?;
        if !repo.cfg.perennial.is_empty() {
            set("git-town.perennial-branches", &repo.cfg.perennial.join(" "))?;
        }
        for (k, v) in [
            ("git-town.sync-feature-strategy", "rebase"),
            ("git-town.sync-perennial-strategy", "ff-only"),
            ("git-town.ship-strategy", "fast-forward"),
            ("git-town.share-new-branches", "no"),
            ("git-town.unknown-branch-type", "feature"),
        ] {
            set(k, v)?;
        }
        println!("wt: git and git-town configured (trunk {})", repo.trunk);
    } else {
        println!(
            "wt: git configured (trunk {}); git-town not installed, which is fine",
            repo.trunk
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::glob_match;
    #[test]
    fn globs() {
        assert!(glob_match(b"*.png", b"a.png"));
        assert!(glob_match(b"Screenshot-*.png", b"Screenshot-1.png"));
        assert!(!glob_match(b"*.png", b"a.jpg"));
        assert!(glob_match(b"*", b"anything"));
    }
}
