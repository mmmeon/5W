//! `5w wt merge`: branches merged into a trial branch's worktree, to test them
//! together before any lands, for a caller whose git cannot write there. Run as
//! `5w wt rebase` is, through the same gate, checks and lock (`commit::gate`,
//! `hold`), with nothing git config names run (`Shut::for_merge`) and a resolved
//! file read by 5w itself (`rebase::resolved`). It keeps no state but git's own.
//!
//! A trial branch is known by its name alone, `trial/<what>`, and by no task
//! naming it: work to be reviewed gains no merge commit. See the manual's
//! *Committing from a sandbox*.

use crate::bail;
use crate::commit::{self, Held, Who};
use crate::git::{self, Shut};
use crate::queue::State;
use crate::rebase::{self, reason, some};
use crate::store::Repo;
use crate::util::{Res, read_nofollow, shell_word, short};
use crate::writable;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// What a trial branch's name starts with.
const TRIAL: &str = "trial/";

const MERGE: Who = Who {
    name: "5w wt merge",
    commits: true,
    hooks: &["pre-merge-commit", "post-merge", "post-checkout"],
    attrs: &["filter", "merge"],
    shut: Shut::for_merge,
};

/// It makes no commit, and is the way out (as `rebase`'s).
const ABORT: Who = Who {
    commits: false,
    attrs: &[],
    ..MERGE
};

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Start,
    Continue,
    Abort,
}

/// The trial branch, and the worktree and git directory it is checked out in.
struct Trial {
    branch: String,
    top: PathBuf,
    git_dir: PathBuf,
}

pub fn run(repo: &Repo, args: &[String]) -> Res<()> {
    let usage = "usage: 5w wt merge [--into trial/<what>] (<branch>... | --continue | --abort)";
    let (mut from, mut into, mut step) = (Vec::new(), None, Step::Start);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--into" if into.is_none() => into = Some(it.next().ok_or(usage)?.clone()),
            "--continue" if step == Step::Start => step = Step::Continue,
            "--abort" if step == Step::Start => step = Step::Abort,
            "--into" | "--continue" | "--abort" => bail!("{usage}"),
            f if f.starts_with('-') => {
                return Err(crate::wt::unknown_flag(repo, "merge", &git::esc_text(f)));
            }
            b => from.push(b.to_string()),
        }
    }
    if from.is_empty() != (step != Step::Start) {
        bail!("{usage}");
    }
    commit::gate(MERGE.name)?;
    let rerun = writable::command_line(&format!("{} merge", repo.cfg.cmd_wt), args);
    let who = if step == Step::Abort { &ABORT } else { &MERGE };
    let t = trial(repo, who, into)?;
    match (step, commit::in_progress(&t.git_dir)) {
        (Step::Start, None) => start(repo, &t, &from, &rerun),
        (Step::Start, Some(what)) => Err(commit::in_middle(repo, &t.top, what)),
        (Step::Continue, Some("merge")) => go_on(repo, &t, &rerun),
        (Step::Abort, Some("merge")) => abort(repo, &t, &rerun),
        _ => bail!("no merge is under way on {}", git::esc_text(&t.branch)),
    }
}

/// How a merge under way in the worktree at `top` ends, where these commands end
/// it: one on a trial branch.
pub fn ways(repo: &Repo, top: &Path) -> Option<String> {
    let head = git::head_one_level(top)?;
    let branch = head.strip_prefix("refs/heads/")?;
    branch.starts_with(TRIAL).then(|| {
        let merge = format!("{} merge --into {}", repo.cfg.cmd_wt, shell_word(branch));
        format!(
            "`{merge} --continue` takes it once its conflicts are resolved, `{merge} --abort` drops it"
        )
    })
}

/// The trial branch `into`, or without one the branch of the worktree 5w was
/// started in, held to what `commit::worktree` asks of any.
fn trial(repo: &Repo, who: &Who, into: Option<String>) -> Res<Trial> {
    let branch = into.or_else(|| {
        let top = git::worktree_top(&repo.cwd).ok()??;
        let head = git::head_one_level(&top)?;
        head.strip_prefix("refs/heads/").map(String::from)
    });
    let Some(branch) = branch.as_ref().filter(|b| b.starts_with(TRIAL)) else {
        bail!(
            "{} no trial branch, and work to be reviewed gains no merge commits: `{wt} new {TRIAL}<what>`, then `{wt} merge --into {TRIAL}<what> <branch>...`",
            match &branch {
                Some(b) => format!("{} is", git::esc_text(b)),
                None => "here is".into(),
            },
            wt = repo.cfg.cmd_wt
        );
    };
    let (branch, top) = commit::worktree(repo, who, Some(branch.clone()))?;
    let git_dir = git::worktree_git_dir(&top)?;
    Ok(Trial {
        branch,
        top,
        git_dir,
    })
}

/// Refuse a branch some task names, whatever its state, or would be given.
fn untasked(repo: &Repo, branch: &str) -> Res<()> {
    let all = rebase::reviewed_queue(repo, branch)?;
    if let Some(t) = all.iter().find(|t| {
        t.branch.as_deref() == Some(branch)
            || (t.state != State::Done && crate::tasks::suggested_branch(t) == branch)
    }) {
        bail!(
            "{} is #{}'s branch, which gains no merge commits; try it in a trial of another name: `{} new {TRIAL}<what>`",
            git::esc_text(branch),
            t.id,
            repo.cfg.cmd_wt
        );
    }
    Ok(())
}

fn tip(repo: &Repo, branch: &str) -> Res<String> {
    git::rev(&repo.primary, &format!("refs/heads/{branch}"))
        .ok_or_else(|| format!("cannot resolve {}", git::esc_text(branch)))
}

fn start(repo: &Repo, t: &Trial, from: &[String], rerun: &str) -> Res<()> {
    let (p, top) = (&repo.primary, &t.top);
    let (b, shown) = (git::esc_text(&t.branch), git::esc_path(top));
    untasked(repo, &t.branch)?;
    // Each by the commit it is at now, before the first is merged.
    let mut todo = Vec::new();
    for f in from {
        if *f == t.branch || !git::branch_exists(p, f) {
            bail!("no branch {} to merge into {b}", git::esc_text(f));
        }
        todo.push((f, tip(repo, f)?));
    }
    let held = commit::hold(repo, &MERGE, &t.branch, top, &t.git_dir, rerun)?;
    held.shut.every_call();
    // A submodule whose commit an earlier merge moved is left checked out where it
    // was, as git leaves it: nothing to commit, and nothing a merge looks at.
    let (index, _) = rebase::index(top, &held.shut)?;
    let subs: Vec<String> = index
        .iter()
        .filter(|(_, (mode, _))| mode == "160000")
        .map(|(p, _)| git::esc_bytes(p))
        .collect();
    let mut dirty = git::dirty_paths(top)?;
    dirty.retain(|p| !subs.contains(p));
    if !dirty.is_empty() {
        bail!(
            "{b} has uncommitted files in {shown}: {}; commit or remove them, then run again",
            some(&dirty)
        );
    }
    crate::lint::say_note();
    let began = tip(repo, &t.branch)?;
    let mut merged: Vec<String> = Vec::new();
    for (n, (f, theirs)) in todo.iter().enumerate() {
        let name = git::esc_text(f);
        let head = tip(repo, &t.branch)?;
        if git::is_ancestor(p, theirs, &head) {
            merged.push(name);
            continue;
        }
        // What a stop leaves: the branches before it are in, those after are not.
        let rest = || {
            let left: Vec<String> = from[n + 1..].iter().map(|b| shell_word(b)).collect();
            let mut s = match &merged[..] {
                [] => String::new(),
                all => format!("; {b} holds {}", some(all)),
            };
            if !left.is_empty() {
                s += &format!(
                    "; then `{} merge --into {} {}`",
                    repo.cfg.cmd_wt,
                    shell_word(&t.branch),
                    left.join(" ")
                );
            }
            s
        };
        // A merge over several bases merges those first, commits `subs_kept`
        // would not have been asked about.
        match git::merge_bases(p, &head, theirs).map_or(0, |s| s.lines().count()) {
            1 => {}
            0 => bail!("{name} shares no history with {b}{}", rest()),
            _ => bail!(
                "{name} and {b} have more than one merge base, which {} does not merge; the owner merges it with git{}",
                MERGE.name,
                rest()
            ),
        }
        git::subs_kept_replaying(top, &head, theirs)?;
        let o = git::merge(top, theirs, &message(f, &t.branch))?;
        if commit::in_progress(&t.git_dir).is_some() {
            let (_, unmerged) = rebase::index(top, &held.shut)?;
            let files: Vec<String> = unmerged.keys().map(|p| git::esc_bytes(p)).collect();
            let ways = ways(repo, top).unwrap_or_default();
            if files.is_empty() {
                bail!(
                    "the merge of {name} into {b} stopped in {shown}: {}: {ways}{}",
                    reason(&o),
                    rest()
                );
            }
            bail!(
                "the merge of {name} into {b} stopped in conflict: {}; edit them in {shown}: {ways}{}",
                some(&files),
                rest()
            );
        }
        let now = tip(repo, &t.branch)?;
        if !o.ok || git::commit_parents(p, &now)? != format!("{now} {head} {theirs}") {
            bail!(
                "{name} was not merged into {b} in {shown}: {}{}",
                reason(&o),
                rest()
            );
        }
        merged.push(name);
    }
    say(repo, t, &merged, &began)
}

fn message(from: &str, into: &str) -> String {
    format!("Merge branch '{from}' into {into}")
}

fn say(repo: &Repo, t: &Trial, merged: &[String], began: &str) -> Res<()> {
    println!(
        "wt: {} holds {}, now {} (was {})",
        git::esc_text(&t.branch),
        some(merged),
        short(&tip(repo, &t.branch)?),
        short(began)
    );
    Ok(())
}

/// The one commit the merge under way in `t` brings in. One of more than one, or
/// that put a stash aside, is not 5w's: ending it here would lose something.
fn theirs(t: &Trial) -> Res<String> {
    let stash = t.git_dir.join("MERGE_AUTOSTASH");
    let no_stash = matches!(stash.symlink_metadata(), Err(e) if e.kind() == ErrorKind::NotFound);
    let head = read_nofollow(&t.git_dir.join("MERGE_HEAD")).unwrap_or_default();
    match head.lines().collect::<Vec<_>>()[..] {
        [one] if no_stash => git::rev(&t.top, one.trim()),
        _ => None,
    }
    .ok_or_else(|| {
        format!(
            "the merge in {} is not one {} began; the owner finishes or aborts it with git",
            git::esc_path(&t.top),
            MERGE.name
        )
    })
}

fn held(repo: &Repo, who: &Who, t: &Trial, rerun: &str) -> Res<Held> {
    let held = commit::hold(repo, who, &t.branch, &t.top, &t.git_dir, rerun)?;
    held.shut.every_call();
    crate::lint::say_note();
    Ok(held)
}

fn go_on(repo: &Repo, t: &Trial, rerun: &str) -> Res<()> {
    let (p, top) = (&repo.primary, &t.top);
    // Named by a task since it stopped, it gains no merge any more either.
    untasked(repo, &t.branch)?;
    let held = held(repo, &MERGE, t, rerun)?;
    let theirs = theirs(t)?;
    let head = tip(repo, &t.branch)?;
    let subject = read_nofollow(&t.git_dir.join("MERGE_MSG"))
        .ok()
        .and_then(|m| m.lines().next().map(str::to_string))
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .unwrap_or_else(|| message(short(&theirs), &t.branch));
    // Not so only where a run was killed between the commit and the state's end.
    if !git::is_ancestor(p, &theirs, &head) {
        git::subs_kept_replaying(top, &head, &theirs)?;
        // Begun by hand, its markers name the branch as git's message does.
        let name = subject.split('\'').nth(1).unwrap_or(&theirs);
        let set = rebase::resolved(top, &held.shut, &[&theirs, name], MERGE.name)?;
        git::index_info(top, &held.shut, &commit::index_info(&set, &head))?;
        let tree = git::index_tree(top, &held.shut)?;
        let new = git::commit_tree_unsigned(top, &tree, &[&head, &theirs], &subject)?;
        git::move_branch(top, &held.shut, &t.branch, &new, &head, MERGE.name)?;
    }
    git::merge_quit(top, &held.shut)?;
    say(repo, t, &[git::esc_text(&subject)], &head)
}

fn abort(repo: &Repo, t: &Trial, rerun: &str) -> Res<()> {
    let _held = held(repo, &ABORT, t, rerun)?;
    let theirs = theirs(t)?;
    let b = git::esc_text(&t.branch);
    let head = tip(repo, &t.branch)?;
    // A run killed once the commit was made: there is no going back to before it.
    if git::is_ancestor(&repo.primary, &theirs, &head) {
        bail!(
            "{b} holds that merge already, at {}; `{} merge --into {} --continue` ends it",
            short(&head),
            repo.cfg.cmd_wt,
            shell_word(&t.branch)
        );
    }
    // Not `merge --abort`: that refuses over an edit to a file merged cleanly.
    git::reset_hard(&t.top, &head);
    if commit::in_progress(&t.git_dir).is_some() {
        bail!(
            "the merge in {} could not be aborted; the owner runs `git merge --abort` there",
            git::esc_path(&t.top)
        );
    }
    println!("wt: {b} is at {}, as before that merge", short(&head));
    Ok(())
}
