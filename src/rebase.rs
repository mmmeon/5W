//! `5w wt rebase` and `5w wt unstage`: what else a caller who can edit a 5w
//! worktree's files cannot do there, git keeping the rebase state, index and
//! HEAD under `<common>/worktrees/<id>`. Run as `5w commit` is, for the same
//! caller, through the same gate and checks (`commit::gate`, `hold`): only
//! hardened, nothing git config names run, and a resolved file read by 5w
//! itself, never by git from a path. The replay itself is `ship --sync`'s. See
//! the README's *Committing from a sandbox*.

use crate::bail;
use crate::commit::{self, Change, Entry, Got, Who};
use crate::git::{self, Shut};
use crate::queue::{self, State};
use crate::store::Repo;
use crate::util::{Res, read_nofollow, shell_word, short};
use crate::writable;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const REBASE: Who = Who {
    name: "5w wt rebase",
    commits: true,
    hooks: &["pre-rebase", "post-rewrite", "post-checkout"],
    attrs: &["filter", "merge"],
    shut: Shut::for_rebase,
};

/// It makes no commit, and is the way out: nothing the owner's setup would have
/// had run keeps a caller from it.
const ABORT: Who = Who {
    commits: false,
    attrs: &[],
    ..REBASE
};

const UNSTAGE: Who = Who {
    name: "5w wt unstage",
    ..ABORT
};

/// Whether `5w wt rebase <branch> --abort` would act in the worktree at `top`:
/// what another command may name for a rebase of `branch` it found there.
pub fn acts_in(repo: &Repo, branch: &str, top: &Path) -> bool {
    commit::gate(ABORT.name).is_ok() && commit::allowed(repo, &ABORT, branch, top).is_ok()
}

/// How a caller who cannot rebase by hand resolves the conflict that stopped the
/// `ship --sync` of `branch`, whose tasks are `rows`: the review ends first, since
/// `movable` keeps a commit under review where it is. `None` where that is not to
/// be had: `5w wt rebase` would refuse the worktree at `top` (asked all it asks, as
/// ending a review for nothing costs one) or the branch, for one stacked on it, or
/// the task is archived.
pub fn way_back(repo: &Repo, rows: &[queue::Task], branch: &str, top: &Path) -> Option<String> {
    if !acts_in(repo, branch, top) || !stacked_on(repo, branch).is_empty() {
        return None;
    }
    let git_dir = git::worktree_git_dir(top).ok()?;
    commit::hold(repo, &REBASE, branch, top, &git_dir, "").ok()?;
    let (tasks, b) = (&repo.cfg.cmd_tasks, shell_word(branch));
    let rebase = format!("{} rebase {b}", repo.cfg.cmd_wt);
    let mut held = Vec::new();
    for t in rows {
        match frees(repo, t, branch) {
            Some(Ok(free)) => held.push((t.id, free)),
            Some(Err(_)) => return None,
            None => {}
        }
    }
    let mut steps: Vec<String> = held.iter().map(|(_, free)| free.clone()).collect();
    steps.push(format!("`{rebase}`"));
    steps.push("edit the files it names".into());
    steps.push(format!("`{rebase} --continue`"));
    if held.is_empty() {
        steps.push("ship again".into());
    }
    for (id, _) in &held {
        steps.push(format!("`{tasks} submit {id} {b}`"));
    }
    let review = if held.is_empty() {
        ""
    } else {
        " for a new review"
    };
    Some(steps.join(", ") + review)
}

/// The most paths a refusal names.
const NAMED: usize = 20;

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Start,
    Continue,
    Abort,
}

pub fn run(repo: &Repo, args: &[String]) -> Res<()> {
    let usage = "usage: 5w wt rebase [<branch>] [--continue | --abort]";
    let (mut branch, mut step) = (None, Step::Start);
    for a in args {
        let to = match a.as_str() {
            "--continue" => Step::Continue,
            "--abort" => Step::Abort,
            f if f.starts_with('-') => {
                return Err(crate::wt::unknown_flag(repo, "rebase", &git::esc_text(f)));
            }
            b if branch.is_none() => {
                branch = Some(b.to_string());
                continue;
            }
            _ => bail!("{usage}"),
        };
        if step != Step::Start {
            bail!("{usage}");
        }
        step = to;
    }
    commit::gate(REBASE.name)?;
    let rerun = writable::command_line(&format!("{} rebase", repo.cfg.cmd_wt), args);
    let open = under_way(repo, branch.as_deref())?;
    match (step, open) {
        (Step::Start, None) => start(repo, branch, &rerun),
        (Step::Start, Some(o)) => bail!(
            "{} is mid-rebase in {}; {}",
            git::esc_text(&o.branch),
            git::esc_path(&o.top),
            ways(repo, &o.branch)
        ),
        (Step::Continue, Some(o)) => go_on(repo, &o, &rerun),
        (Step::Abort, Some(o)) => abort(repo, &o, &rerun),
        (_, None) => bail!(
            "no rebase is under way {}",
            match &branch {
                Some(b) => format!("on {}", git::esc_text(b)),
                None => "here; name the branch, or run it in its worktree".into(),
            }
        ),
    }
}

/// `5w wt unstage`: the index back to HEAD, what a killed `5w commit` left staged
/// dropped, and no file touched.
pub fn unstage(repo: &Repo, args: &[String]) -> Res<()> {
    let branch = match args {
        [] => None,
        [b] if !b.starts_with('-') => Some(b.clone()),
        _ => match args.iter().find(|a| a.starts_with('-')) {
            Some(f) => {
                return Err(crate::wt::unknown_flag(repo, "unstage", &git::esc_text(f)));
            }
            None => bail!("usage: 5w wt unstage [<branch>]"),
        },
    };
    commit::gate(UNSTAGE.name)?;
    if let Some(o) = under_way(repo, branch.as_deref())? {
        bail!(
            "{} is mid-rebase in {}, whose index holds its conflicts; {}",
            git::esc_text(&o.branch),
            git::esc_path(&o.top),
            ways(repo, &o.branch)
        );
    }
    let rerun = writable::command_line(&format!("{} unstage", repo.cfg.cmd_wt), args);
    let (branch, top) = commit::worktree(repo, &UNSTAGE, branch)?;
    let git_dir = git::worktree_git_dir(&top)?;
    if let Some(what) = commit::in_progress(&git_dir) {
        return Err(commit::in_middle(repo, &top, what));
    }
    let held = commit::hold(repo, &UNSTAGE, &branch, &top, &git_dir, &rerun)?;
    let n = commit::split_z(&git::staged_z(&top, &held.shut)?).count();
    git::index_to_head(&top, &held.shut)?;
    println!(
        "wt: {} {n} path(s) unstaged in {}, the files as they were",
        git::esc_text(&branch),
        git::esc_path(&top)
    );
    Ok(())
}

/// A rebase under way: the branch it moves, and the worktree and git directory it
/// runs in.
struct Open {
    branch: String,
    top: PathBuf,
    git_dir: PathBuf,
}

/// How a rebase under way on `branch` ends.
fn ways(repo: &Repo, branch: &str) -> String {
    format!(
        "`{wt} rebase {b} --continue` goes on once its conflicts are resolved, `{wt} rebase {b} --abort` puts the branch back",
        wt = repo.cfg.cmd_wt,
        b = shell_word(branch)
    )
}

/// The rebase under way on `branch`, or without one named in the worktree 5w was
/// started in, by git's own state for it, which a killed run leaves too.
fn under_way(repo: &Repo, branch: Option<&str>) -> Res<Option<Open>> {
    let at = match branch {
        Some(b) => match crate::wt::busy_branches(repo)?.remove(b) {
            Some(busy) if busy.op == "rebase" => busy.dir,
            _ => return Ok(None),
        },
        None => repo.cwd.clone(),
    };
    let Some(top) = git::worktree_top(&at)? else {
        return Ok(None);
    };
    let git_dir = git::worktree_git_dir(&top)?;
    let Some(name) = ["rebase-merge", "rebase-apply"]
        .iter()
        .find_map(|d| read_nofollow(&git_dir.join(d).join("head-name")).ok())
    else {
        return Ok(None);
    };
    let Some(own) = name.trim().strip_prefix("refs/heads/") else {
        bail!(
            "{} is in the middle of a rebase of no branch; the owner finishes or aborts it",
            git::esc_path(&top)
        );
    };
    // One in another worktree that is to move this branch too (`--update-refs`).
    if let Some(b) = branch.filter(|b| *b != own) {
        crate::wt::refuse_busy(repo, b, &["rebase"], "run again")?;
    }
    Ok(Some(Open {
        branch: own.to_string(),
        top,
        git_dir,
    }))
}

/// The branches stacked on `branch` that exist, printable.
pub(crate) fn stacked_on(repo: &Repo, branch: &str) -> Vec<String> {
    crate::wt::children(repo, branch)
        .into_iter()
        .filter(|c| git::branch_exists(&repo.primary, c))
        .map(|c| git::esc_text(&c))
        .collect()
}

/// `b is stacked`, or `b, c are stacked`.
pub(crate) fn stacked_are(all: &[String]) -> String {
    match all {
        [one] => format!("{one} is stacked"),
        all => format!("{} are stacked", some(all)),
    }
}

/// The command that ends the review holding `branch` at the commit `t` submitted or
/// had accepted, or `None` where `t` holds nothing there. `Err`: no command does,
/// the task being archived, and what does.
fn frees(repo: &Repo, t: &queue::Task, branch: &str) -> Option<Res<String>> {
    let (p, tasks) = (&repo.primary, &repo.cfg.cmd_tasks);
    if t.state == State::Review {
        return Some(Ok(format!("`{tasks} reject {} <reason>`", t.id)));
    }
    // Accepted and not landed yet: a landing takes the branch away, and a
    // new one of its name does not hold the commit.
    if t.state == State::Done
        && let Some(git::Recorded::Commit(r)) = t.reviewed.as_ref().map(|r| git::recorded(p, r))
        && git::is_ancestor(p, &r, &format!("refs/heads/{branch}"))
        && !git::is_ancestor(p, &r, &format!("refs/heads/{}", repo.trunk))
    {
        // Not to be read is as good as archived: the branch is held either way.
        let live = repo.committed().ok().flatten().unwrap_or_default();
        return Some(match queue::parse(&live).iter().any(|l| l.id == t.id) {
            true => Ok(format!("`{tasks} open {}`", t.id)),
            false => Err(crate::store::archived(repo, t.id)),
        });
    }
    None
}

/// The trunk's queue, archive included, each task as its review has it. Refused
/// where a submit of `branch` may be missed.
pub(crate) fn reviewed_queue(repo: &Repo, branch: &str) -> Res<Vec<queue::Task>> {
    let b = git::esc_text(branch);
    let mut all = queue::parse(&repo.committed()?.unwrap_or_default());
    all.extend(queue::parse(&repo.committed_archive()?));
    // `overlay` leaves out what it cannot read: a submit missed would let the
    // submitted commit be replaced.
    crate::review::all_logs(repo).map_err(|e| {
        format!(
            "{}, so a submit of {b} may be missed — {}, then run again",
            e.what, e.fix
        )
    })?;
    crate::review::overlay(repo, &mut all);
    Ok(all)
}

/// Refuse to move a branch another is stacked on, or one that holds a commit
/// somebody was asked to review, or did. Returns the queue, archive included.
fn movable(repo: &Repo, branch: &str) -> Res<Vec<queue::Task>> {
    let b = git::esc_text(branch);
    let sync = format!(
        "`{} {} --sync` brings it up to date as it lands",
        repo.cfg.cmd_ship,
        shell_word(branch)
    );
    let stacked = stacked_on(repo, branch);
    if !stacked.is_empty() {
        bail!(
            "{} on {b}, which would keep its old commits; {sync}, and where that conflicts the owner rebases them by hand",
            stacked_are(&stacked)
        );
    }
    let all = reviewed_queue(repo, branch)?;
    for t in all.iter().filter(|t| t.branch.as_deref() == Some(branch)) {
        let Some(free) = frees(repo, t, branch) else {
            continue;
        };
        let how = match (t.state, &t.reviewed) {
            (State::Done, Some(r)) => format!("accepted on {b} at {}", short(r)),
            _ => format!("submitted on {b} and waits for review"),
        };
        let before = match free {
            Ok(free) => {
                format!("to rebase it before that, {free} first, and submit it again after")
            }
            Err(archived) => archived,
        };
        bail!(
            "#{} is {how}, so {b} stays as it is; {sync}; {before}",
            t.id
        );
    }
    Ok(all)
}

fn start(repo: &Repo, branch: Option<String>, rerun: &str) -> Res<()> {
    let p = &repo.primary;
    let (branch, top) = commit::worktree(repo, &REBASE, branch)?;
    let git_dir = git::worktree_git_dir(&top)?;
    if let Some(what) = commit::in_progress(&git_dir) {
        return Err(commit::in_middle(repo, &top, what));
    }
    let all = movable(repo, &branch)?;
    let held = commit::hold(repo, &REBASE, &branch, &top, &git_dir, rerun)?;
    // What the rebase runs under, in the calls `ship --sync` makes too.
    held.shut.every_call();
    let (b, shown) = (git::esc_text(&branch), git::esc_path(&top));
    let dirty = git::dirty_paths(&top)?;
    if !dirty.is_empty() {
        bail!(
            "{b} has uncommitted files in {shown}: {}; commit them (`{} commit {} -m <message> --all`), then run again",
            some(&dirty),
            repo.cfg.cmd_tasks,
            shell_word(&branch)
        );
    }
    let sha = |b: &str| {
        git::rev(p, &format!("refs/heads/{b}"))
            .ok_or_else(|| format!("cannot resolve {}", git::esc_text(b)))
    };
    // A parent that is gone has landed, or was given up: the trunk, as `wt ls` has it.
    let parent = git::parent_of(p, &branch)
        .filter(|b| git::branch_exists(p, b))
        .unwrap_or_else(|| repo.trunk.clone());
    let (tip, onto) = (sha(&branch)?, sha(&parent)?);
    let on = git::esc_text(&parent);
    if git::is_ancestor(p, &onto, &tip) {
        println!("wt: {b} already holds {on} at {}", short(&onto));
        return Ok(());
    }
    // What a landed parent left in the branch is cut away as `ship --sync` cuts
    // it, unless the branch it goes onto still holds the same commits.
    let up =
        crate::ship::sync_upstream(repo, &all, &tip)?.filter(|up| !git::is_ancestor(p, up, &onto));
    git::subs_kept_replaying(&top, &onto, &tip)?;
    crate::lint::say_note();
    let o = match &up {
        Some(up) => git::rebase_onto(&top, &onto, up)?,
        None => git::rebase(&top, &onto)?,
    };
    if !o.ok
        && let Some(why) = crate::ship::rebase_refused(&top, &o)
    {
        bail!("rebase onto {on} was refused in {shown}, {b} is as it was: {why}");
    }
    let open = Open {
        branch,
        top,
        git_dir,
    };
    ended(repo, &open, &held.shut, &o, &tip, &onto)
}

fn go_on(repo: &Repo, open: &Open, rerun: &str) -> Res<()> {
    let Open {
        branch,
        top,
        git_dir,
    } = open;
    commit::allowed(repo, &REBASE, branch, top)?;
    let state = |f: &str| read_nofollow(&git_dir.join("rebase-merge").join(f));
    if let Some(what) = not_ours(&state) {
        bail!(
            "the rebase in {} is not one {} continues ({what}); the owner finishes it, or `{} rebase {} --abort` puts the branch back",
            git::esc_path(top),
            REBASE.name,
            repo.cfg.cmd_wt,
            shell_word(branch)
        );
    }
    // Submitted or stacked on since it stopped, it is not moved any more either.
    movable(repo, branch)?;
    let held = commit::hold(repo, &REBASE, branch, top, git_dir, rerun)?;
    held.shut.every_call();
    let commit_in = |f: &str| {
        state(f)
            .ok()
            .and_then(|s| git::rev(top, s.trim()))
            .ok_or_else(|| {
                format!(
                    "{} holds no commit; `{} rebase {} --abort` puts the branch back",
                    git::esc_path(&git_dir.join("rebase-merge").join(f)),
                    repo.cfg.cmd_wt,
                    shell_word(branch)
                )
            })
    };
    let (tip, onto) = (commit_in("orig-head")?, commit_in("onto")?);
    git::subs_kept_replaying(top, &onto, &tip)?;
    // The commit it stopped at, whose resolution this is. Git records none for a
    // pick it was killed in, nor for one it is to try again.
    let stopped = commit_in("stopped-sha").ok();
    let label: Vec<&str> = stopped.as_deref().into_iter().collect();
    let set = resolved(top, &held.shut, &label, REBASE.name)?;
    match stopped {
        None if !set.is_empty() || !git::staged_z(top, &held.shut)?.is_empty() => bail!(
            "the rebase of {} in {} did not stop at a conflict, and the changes left in it belong to no commit; `{} rebase {} --abort` puts the branch back",
            git::esc_text(branch),
            git::esc_path(top),
            repo.cfg.cmd_wt,
            shell_word(branch)
        ),
        None => crate::lint::say_note(),
        Some(of) => {
            crate::lint::say_note();
            git::index_info(top, &held.shut, &commit::index_info(&set, &tip))?;
            let head = git::rev(top, "HEAD").ok_or("cannot resolve HEAD")?;
            let tree = git::index_tree(top, &held.shut)?;
            // No change left in it: dropped, as git drops one.
            if tree != git::tree_of(top, &head)? {
                let new = git::replay_commit(top, &held.shut, &of, &tree, &head)?;
                git::move_head(top, &held.shut, &new, &head)?;
            }
        }
    }
    let o = git::rebase_continue(top)?;
    ended(repo, open, &held.shut, &o, &tip, &onto)
}

/// Why `--continue` leaves the rebase whose state `read` reads to the owner: only
/// one that picks commits, as `wt rebase` begins it, runs nothing. An `exec` line
/// of an interactive one would run in files the caller wrote.
fn not_ours(read: &dyn Fn(&str) -> std::io::Result<String>) -> Option<String> {
    let there = |f: &str| !matches!(read(f), Err(e) if e.kind() == ErrorKind::NotFound);
    if !there("head-name") {
        return Some("it was begun with --apply".into());
    }
    for (f, what) in [
        ("gpg_sign_opt", "it signs"),
        ("strategy", "it names a merge strategy of its own"),
        ("autostash", "it holds a stash"),
        ("update-refs", "it moves other branches"),
    ] {
        // Git leaves `update-refs` empty when there is nothing in it.
        // The strategy is there where git config names one, as `Shut::for_rebase` does.
        let plain = |s: String| match f {
            "strategy" => matches!(s.trim(), "ort" | "recursive"),
            _ => s.trim().is_empty(),
        };
        if there(f) && !read(f).is_ok_and(plain) {
            return Some(what.into());
        }
    }
    // Each there only when asked for, its content git's own matter. The commit 5w
    // makes itself would lack what git gives the others.
    for (f, what) in [
        ("signoff", "it signs off"),
        ("cdate_is_adate", "it sets the dates of its commits"),
        ("ignore_date", "it sets the dates of its commits"),
        ("trailer", "it adds a trailer"),
    ] {
        if there(f) {
            return Some(what.into());
        }
    }
    let steps = |f: &str| match read(f) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        r => r,
    };
    let (Ok(todo), Ok(done)) = (steps("git-rebase-todo"), steps("done")) else {
        return Some("its list of steps cannot be read".into());
    };
    // The step it stopped at too: an `edit` or `squash` has its own commit to make.
    done.lines()
        .last()
        .into_iter()
        .chain(todo.lines())
        .filter_map(|l| l.split_whitespace().next())
        .find(|w| !matches!(*w, "pick" | "p" | "noop") && !w.starts_with('#'))
        .map(|w| format!("it has the step {}", git::esc_text(w)))
}

/// Every change in the worktree of a rebase or merge (run by `cmd`) that stopped, as
/// index entries read as `5w commit` reads them. The worktree was clean when it
/// began, so they are the resolution, new files included. Refused while a file git
/// left in conflict still holds its markers, which name one of `stopped`.
pub(crate) fn resolved(top: &Path, shut: &Shut, stopped: &[&str], cmd: &str) -> Res<Vec<Change>> {
    let (index, unmerged) = index(top, shut)?;
    let filemode = commit::filemode(top);
    let mut set = Vec::new();
    for e in commit::split_z(&git::worktree_status(top, shut)?) {
        // `XY <path>`: Y a space is a path as the index has it.
        if e.len() < 4 || e[1] == b' ' {
            continue;
        }
        let path = &e[3..];
        let conflict = unmerged.get(path);
        let was = conflict.or(index.get(path));
        // What a submodule has checked out does not follow the commits replayed.
        if conflict.is_none() && was.is_some_and(|(m, _)| m == "160000") {
            continue;
        }
        if was.is_none() && git::placeholder(&top.join(OsStr::from_bytes(path))) {
            continue;
        }
        if conflict.is_some() && holds_marker(top, path, stopped)? {
            bail!(
                "{} still holds the conflict's markers; resolve it, then run again",
                git::esc_bytes(path)
            );
        }
        let way = format!(
            "{cmd} does not record one — move it out of the worktree, or the owner finishes this"
        );
        let entry = commit::read_entry(top, shut, path, was, filemode, &way)?;
        set.push((path.to_vec(), entry));
    }
    Ok(set)
}

type Entries = BTreeMap<Vec<u8>, Entry>;

/// The index: the merged entries, and those in conflict, by our side's where
/// there is one.
pub(crate) fn index(top: &Path, shut: &Shut) -> Res<(Entries, Entries)> {
    let (mut merged, mut unmerged) = (Entries::new(), Entries::new());
    for e in commit::split_z(&git::index_z(top, shut)?) {
        let Some(tab) = e.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let head = String::from_utf8_lossy(&e[..tab]).into_owned();
        let mut f = head.split(' ').map(String::from);
        let (Some(mode), Some(oid), Some(stage)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        let path = e[tab + 1..].to_vec();
        match stage.as_str() {
            "0" => {
                merged.insert(path, (mode, oid));
            }
            // A submodule on any side makes the conflict one.
            _ if mode == "160000" || stage == "2" => {
                let sub = unmerged.get(&path).is_some_and(|(m, _)| m == "160000");
                if !sub {
                    unmerged.insert(path, (mode, oid));
                }
            }
            _ => {
                unmerged.entry(path).or_insert((mode, oid));
            }
        }
    }
    Ok((merged, unmerged))
}

/// Whether the file at `path` holds the line git ends a conflict with while it
/// replays one of `names`, `>>>>>>> <short sha> (<subject>)`, or merges it, by the
/// name it was given. Not any marker, which a file may hold for its own reasons.
fn holds_marker(top: &Path, path: &[u8], names: &[&str]) -> Res<bool> {
    let Got::File(f, _) = commit::open_in(top, path)? else {
        return Ok(false);
    };
    marked(BufReader::new(f), names).map_err(|e| format!("{}: {e}", git::esc_bytes(path)))
}

/// `holds_marker` of what `r` reads. Only the start of a line is kept: a marker is
/// there, and the caller's line may be as long as the disk is large.
fn marked(mut r: impl BufRead, names: &[&str]) -> std::io::Result<bool> {
    const KEPT: u64 = 1024;
    let mut line = Vec::new();
    loop {
        line.clear();
        if (&mut r).take(KEPT).read_until(b'\n', &mut line)? == 0 {
            return Ok(false);
        }
        if line.last() != Some(&b'\n') {
            r.skip_until(b'\n')?;
        }
        let label = line
            .iter()
            .position(|b| *b != b'>')
            .filter(|n| *n > 0)
            .and_then(|n| line[n..].strip_prefix(b" "));
        let named = label.and_then(|l| l.split(|b| b" \r\n:".contains(b)).next());
        if named.is_some_and(|n| {
            names
                .iter()
                .any(|s| s.as_bytes() == n || (n.len() >= 4 && s.as_bytes().starts_with(n)))
        }) {
            return Ok(true);
        }
    }
}

/// Say how git left the rebase of `open`, begun at `tip`: done, or stopped, which
/// is a refusal that names the files in conflict.
fn ended(repo: &Repo, open: &Open, shut: &Shut, o: &git::Out, tip: &str, onto: &str) -> Res<()> {
    let (p, b) = (&repo.primary, git::esc_text(&open.branch));
    let top = git::esc_path(&open.top);
    if commit::in_progress(&open.git_dir).is_none() {
        let now = git::rev(p, &format!("refs/heads/{}", open.branch))
            .ok_or_else(|| format!("cannot resolve {b}"))?;
        // Git exits 0 too when it could not begin (no state directory made).
        if !o.ok || !git::is_ancestor(p, onto, &now) {
            bail!("{b} was not rebased in {top}: {}", reason(o));
        }
        println!(
            "wt: {b} rebased onto {}: {} commit(s), now {} (was {}){}",
            short(onto),
            git::count(p, &format!("{onto}..{now}"))?,
            short(&now),
            short(tip),
            commit::next_submit(repo, &open.branch)
        );
        return Ok(());
    }
    let (_, unmerged) = index(&open.top, shut)?;
    let ways = ways(repo, &open.branch);
    if unmerged.is_empty() {
        bail!("the rebase of {b} stopped in {top}: {}; {ways}", reason(o));
    }
    let files: Vec<String> = unmerged.keys().map(|p| git::esc_bytes(p)).collect();
    let at = git::rev(&open.top, "REBASE_HEAD").map_or("a commit".into(), |c| {
        let subject = git::subject(p, &c).unwrap_or_default();
        format!("{} ({})", short(&c), git::esc_text(&subject))
    });
    bail!(
        "the rebase of {b} stopped at {at}, in conflict: {}; edit them in {top}: {ways}",
        some(&files)
    )
}

pub(crate) fn reason(o: &git::Out) -> String {
    git::esc_text(&crate::util::one_line(&o.stderr))
}

/// `all`, or the first of them and how many more.
pub(crate) fn some(all: &[String]) -> String {
    let more = match all.len().saturating_sub(NAMED) {
        0 => String::new(),
        n => format!(" (+{n} more)"),
    };
    let shown: Vec<&str> = all.iter().take(NAMED).map(String::as_str).collect();
    shown.join(", ") + &more
}

fn abort(repo: &Repo, open: &Open, rerun: &str) -> Res<()> {
    let Open {
        branch,
        top,
        git_dir,
    } = open;
    commit::allowed(repo, &ABORT, branch, top)?;
    let held = commit::hold(repo, &ABORT, branch, top, git_dir, rerun)?;
    held.shut.every_call();
    crate::lint::say_note();
    let o = git::rebase_abort(top)?;
    let b = git::esc_text(branch);
    if !o.ok || commit::in_progress(git_dir).is_some() {
        bail!(
            "the rebase of {b} in {} could not be aborted: {}",
            git::esc_path(top),
            reason(&o)
        );
    }
    let now = git::rev(&repo.primary, &format!("refs/heads/{branch}"))
        .ok_or_else(|| format!("cannot resolve {b}"))?;
    println!("wt: {b} is back at {}, as before the rebase", short(&now));
    Ok(())
}
