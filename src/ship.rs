//! ship — land a reviewed branch on the trunk: one squashed commit, or `--ff`.
//!
//! Every refusal happens before anything irreversible, and names the command
//! that fixes it. Beyond the shell version:
//!
//! - **Ship closes what it lands.** A row still `[~]` is held to what was
//!   submitted, landed, and then accepted by a commit on top of the landing, so
//!   the trunk never moves under the branch and `reviewed:` names a commit the
//!   trunk holds. Under `gate_trunk` that close is the landing record. A row
//!   `--force` does not close authorises nothing, and is recorded nowhere.
//! - **The reviewed change is the change that lands.** `accept` records the
//!   commit it reviewed; ship compares the patch-id of what the branch adds now
//!   against what it added then. A clean rebase passes; a commit added after the
//!   review does not.
//! - **It squashes unless `--ff`**, and `--sync` rebases first. The squash is
//!   built with `commit-tree` on the branch's own tree, parented on the trunk sha
//!   it was just verified against — so it can never silently revert what the
//!   trunk gained — and ungated it carries the row's close (#136). Under
//!   `gate_trunk` the default is `--ff` (#140): the close cannot fold there,
//!   and the reviewed commit landing as is is what a server can check.
//! - **No git-town needed, and no cwd rule.** The fast-forward happens in
//!   whichever worktree holds the trunk, or on the ref when none does.

use crate::bail;
use crate::git;
use crate::queue::{self, State};
use crate::store::Repo;
use crate::util::{Res, shell_word, short};
use crate::wt;
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub const USAGE: &str = "\
usage: 5w ship [<branch> | --accepted] [--sync] [--ff] [-m <message>] [--discard-ignored] [--force]

  --accepted every accepted task's branch, bottom of each stack first; stops at the first refusal
  --sync     rebase the branch's own commits onto the trunk first, in its worktree
  --ff       land the branch's own commits by fast-forward, the close after them
             (default: one squashed commit that carries the close; --no-squash is --ff;
             under gate_trunk the default is --ff)
  --squash   squash under gate_trunk too
  -m         the squash's message (default: composed from the branch's commits); implies --squash
  --discard-ignored   delete gitignored files in the branch's worktree with it
  --force    override the review gate only — never the safety checks

ship lands a submitted task's branch and closes its row on top of it; an accepted row lands as it
is. Behind the trunk by queue commits alone, it rebases without being asked.";

struct Opts {
    sync: bool,
    /// None: the default, a squash ungated and `--ff` under the gate (#140).
    squash: Option<bool>,
    force: bool,
    discard_ignored: bool,
    message: Option<String>,
    /// Record landings whatever `gate_trunk` says: a run whose trunk was gated
    /// before an earlier branch turned it off still reaches a gated server.
    record: bool,
    /// The command as run, for a refusal to name.
    rerun: String,
    /// Landing by the owner's grant (`rule`): what may land.
    rule: Option<ByRule>,
}

/// `Probe` stops before the first write; `Checked` lands only the files of the
/// commit the grant's check passed on.
enum ByRule {
    Probe,
    Checked(String),
}

/// Land `branch` for `accept --by-rule`, or with no checked commit only say
/// whether ship would refuse it: a refusal is cheaper before the check runs.
pub fn by_rule(repo: &Repo, branch: &str, checked: Option<&str>) -> Res<()> {
    let o = Opts {
        sync: true,
        squash: Some(true),
        force: false,
        discard_ignored: false,
        message: None,
        record: false,
        rerun: format!("{} accept --by-rule <id>", repo.cfg.cmd_tasks),
        rule: Some(match checked {
            Some(c) => ByRule::Checked(c.to_string()),
            None => ByRule::Probe,
        }),
    };
    ship(repo, branch, &o)
}

pub fn run(repo: &Repo, args: &[String]) -> Res<()> {
    let mut branch = None;
    let mut accepted = false;
    let mut o = Opts {
        sync: false,
        squash: None,
        force: false,
        discard_ignored: false,
        message: None,
        record: false,
        rerun: crate::writable::command_line(&repo.cfg.cmd_ship, args),
        rule: None,
    };
    let (mut squash_flag, mut ff_flag) = (false, false);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--sync" => o.sync = true,
            "--squash" => squash_flag = true,
            "--ff" | "--no-squash" => ff_flag = true,
            "--force" => o.force = true,
            "--discard-ignored" => o.discard_ignored = true,
            "--accepted" => accepted = true,
            "-m" | "--message" => {
                o.message = Some(args.get(i + 1).ok_or("-m needs a message")?.clone());
                i += 1;
            }
            "-h" | "--help" | "help" => {
                print!("{USAGE}\n");
                return Ok(());
            }
            a if a.starts_with('-') => return Err(crate::tasks::unknown_flag(repo, "ship", a)),
            a => {
                if branch.is_some() {
                    bail!("one branch at a time (every accepted one: --accepted)");
                }
                branch = Some(a.to_string());
            }
        }
        i += 1;
    }
    // A squash unless asked otherwise: it is the one shape that folds the close
    // into the landing (#136, #138). Under the gate nothing folds, so there the
    // default is `--ff`, decided per branch in `ship` (#140).
    if squash_flag && ff_flag {
        bail!("--ff and --squash contradict each other; drop one");
    }
    if o.message.is_some() && ff_flag {
        bail!("-m names a squash's message; drop --ff, or drop -m");
    }
    o.squash = match (squash_flag || o.message.is_some(), ff_flag) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    };
    if accepted {
        if branch.is_some() {
            bail!(
                "--accepted ships every accepted branch; drop the branch name, or drop --accepted"
            );
        }
        if o.message.is_some() {
            bail!("-m would give every branch one message; drop it (a squash composes each)");
        }
        if o.force {
            bail!("--accepted ships only accepted work; --force one branch by name");
        }
    }
    // The review gate, the queue names and the gate settings are the trunk's
    // committed config, as queue commands and the server read them, noting an
    // uncommitted edit. A broken trunk config reads as `open_for_repair` did.
    let (judged, note) = crate::lint::under_committed_rules(repo);
    crate::lint::hold_note(note);
    let repo = judged.as_ref().unwrap_or(repo);
    let named = branch.is_some();
    let res = match accepted {
        true => ship_accepted(repo, o),
        false => match branch.or_else(|| git::current_branch(&repo.cwd)) {
            Some(b) => {
                // The branch came from the current directory: the rerun names it.
                if !named {
                    o.rerun = crate::writable::command_line(&o.rerun, std::slice::from_ref(&b));
                }
                ship(repo, &b, &o)
            }
            None => Err(format!(
                "not on a branch: name the one to ship ({} ship --help)",
                repo.cfg.cmd_tasks
            )),
        },
    };
    crate::lint::noted(res)
}

/// Every branch an accepted task names that still exists, parents before their
/// children, each shipped as `ship <branch>` would; the first refusal stops the run.
fn ship_accepted(repo: &Repo, mut o: Opts) -> Res<()> {
    let p = &repo.primary;
    let committed = repo.committed()?.unwrap_or_default();
    let archived = repo.committed_archive()?;
    let mut branches: Vec<String> = Vec::new();
    for t in queue::parse(&committed)
        .into_iter()
        .chain(queue::parse(&archived))
    {
        if t.state != State::Done || t.via.as_deref() != Some("review") {
            continue;
        }
        let Some(b) = t.branch else { continue };
        if b != repo.trunk
            && !branches.contains(&b)
            && !repo.is_perennial(&b)
            && git::branch_exists(p, &b)
        {
            branches.push(b);
        }
    }
    // Depth in the recorded stack: a branch ships after every parent it has.
    let limit = branches.len();
    let depth = |b: &String| {
        let mut n = 0;
        let mut cur = b.clone();
        while let Some(parent) = git::parent_of(p, &cur) {
            if parent == repo.trunk || !git::branch_exists(p, &parent) || n > limit {
                break;
            }
            n += 1;
            cur = parent;
        }
        n
    };
    let mut order: Vec<(usize, String)> = branches.into_iter().map(|b| (depth(&b), b)).collect();
    order.sort_by_key(|(d, _)| *d);
    // Over a broken trunk config only its repair ships: that goes first.
    if repo.broken.is_some() {
        order.sort_by_key(|(_, b)| {
            git::rev(p, &format!("refs/heads/{b}"))
                .and_then(|t| repo.unrepaired(&t))
                .is_some()
        });
    }
    if order.is_empty() {
        println!("ship: no accepted branch left to ship");
        return Ok(());
    }
    let mut shipped: Vec<String> = Vec::new();
    // Everything this run lands reaches the server in one push, which `ci` judges
    // by the trunk's config before the run. A landing that changes the config:
    // the rest ships under the new one, recording landings if either gates the
    // trunk, unless it renames what that judgement reads; then the run stops.
    let mut reopened: Option<Repo> = None;
    let config_at = |r: &Repo| {
        git::show_file(
            p,
            &format!("refs/heads/{}", r.trunk),
            crate::store::CONFIG_FILE,
        )
    };
    o.record = repo.cfg.gate_trunk;
    for (_, b) in &order {
        let cur = reopened.as_ref().unwrap_or(repo);
        let before = config_at(cur);
        if let Err(e) = ship(cur, b, &o) {
            let done = match shipped.is_empty() {
                true => "none shipped".to_string(),
                false => format!("shipped {}", shipped.join(" ")),
            };
            bail!("stopped at {b}: {e} ({done})");
        }
        shipped.push(b.clone());
        if shipped.len() == order.len() || config_at(cur) == before {
            continue;
        }
        let again = |cmd: &str| {
            println!(
                "ship: {b} changed {}'s {} — push {}, then `{cmd} --accepted` again ships the rest under it",
                repo.trunk,
                crate::store::CONFIG_FILE,
                repo.trunk,
            );
        };
        // A landed repair: a gated server takes it only alone.
        if repo.broken.is_some() {
            again(&repo.cfg.cmd_ship);
            return Ok(());
        }
        // Opened where the run started, unless its worktree shipped away.
        if !repo.cwd.exists() {
            std::env::set_current_dir(&repo.primary).map_err(|e| e.to_string())?;
        }
        let r = Repo::open_for_repair()
            .map_err(|e| format!("stopped after {b}: {e} (shipped {})", shipped.join(" ")))?;
        // Read under the config the trunk now commits, as the run started.
        let r = crate::lint::under_committed_rules(&r).0.unwrap_or(r);
        let (was, now) = (&repo.cfg, &r.cfg);
        if r.trunk != repo.trunk
            || now.file != was.file
            || now.archive != was.archive
            || now.commit_prefix != was.commit_prefix
        {
            again(&now.cmd_ship);
            return Ok(());
        }
        reopened = Some(r);
    }
    Ok(())
}

fn ship(repo: &Repo, branch: &str, o: &Opts) -> Res<()> {
    let branch = branch.to_string();
    let Opts {
        sync,
        squash,
        force,
        discard_ignored,
        ref message,
        record,
        ref rerun,
        ref rule,
    } = *o;
    let by = rule.as_ref().map(|_| "rule");
    let p = &repo.primary;
    let trunk = &repo.trunk;
    let tasks = &repo.cfg.cmd_tasks;

    // --- eligibility -----------------------------------------------------------------
    if &branch == trunk {
        bail!("{trunk} is the trunk, not shippable");
    }
    if repo.is_perennial(&branch) {
        bail!("{branch} is perennial — never shipped, rebased or deleted");
    }
    if !git::branch_exists(p, &branch) {
        bail!("no such branch: {branch}");
    }
    // A trunk committing a broken config takes only its repair: the server would
    // refuse any other landing, and 5w would not read the trunk after it.
    if let Some(why) =
        git::rev(p, &format!("refs/heads/{branch}")).and_then(|t| repo.unrepaired(&t))
    {
        bail!("{why}");
    }
    // A safety check, not the review gate: --force does not skip it.
    if let Some(tip) = git::rev(p, &format!("refs/heads/{branch}"))
        && let Some(base) = git::merge_base_opt(p, trunk, &tip)
    {
        let bad = crate::lint::local_links(repo, &base, &tip)?;
        if !bad.is_empty() {
            bail!("{}", crate::lint::local_links_refusal(&bad));
        }
    }
    if let Some(parent) = git::parent_of(p, &branch)
        && &parent != trunk
        && git::branch_exists(p, &parent)
    {
        bail!(
            "{branch} is stacked on {parent}; ship that first: `{} {}`",
            repo.cfg.cmd_ship,
            shell_word(&parent)
        );
    }

    // --- the review gate, read from the trunk's committed queue ------------------------
    let committed = repo.committed()?.ok_or_else(|| {
        repo.origin_only_fix().unwrap_or_else(|| {
            format!(
                "{trunk} has no {} — refusing to guess what is reviewed",
                repo.cfg.file
            )
        })
    })?;
    // Archived rows count: an accepted task moved out by `archive` still
    // authorises its branch, and still records what was reviewed.
    let archived = repo.committed_archive()?;
    let mut all: Vec<_> = queue::parse(&committed)
        .into_iter()
        .chain(queue::parse(&archived))
        .collect();
    // A log that cannot be read may hold a rejection, of a task that names the branch
    // nowhere else: `overlay` would leave that task out, so this is asked first.
    let logs = match force {
        true => Default::default(),
        false => crate::review::all_logs(repo).map_err(|e| {
            let branch = git::esc_text(&branch);
            format!("{}, so a rejection of {branch} may be missed — {}, then ship again (--force ships {branch} unreviewed)", e.what, e.fix)
        })?,
    };
    // What is submitted, and on which branch, is the review refs' to say: the
    // trunk's row stays `[ ]` until this ship closes it (`review`).
    crate::review::overlay(repo, &mut all);
    let all = all;
    let rows: Vec<_> = all
        .iter()
        .filter(|t| t.branch.as_deref() == Some(branch.as_str()))
        .cloned()
        .collect();
    let mut notices = Vec::new();
    if rows.is_empty() {
        if !force && let Some((id, now)) = rejected_and_moved(&logs, &all, &branch) {
            bail!(
                "{branch} was rejected for #{id}, which now names {now} — ship that one (--force ships {branch} unreviewed)"
            );
        }
        if repo.cfg.require_task && !force {
            bail!(
                "no task names branch:{branch} and require_task is on (--force ships unreviewed)"
            );
        }
        notices.push(format!(
            "ship: no task references {branch} — shipping unreviewed"
        ));
    }
    // A submitted row is closed by this ship, once the fast-forward has landed
    // it: the reviewer is whoever runs ship, and nothing moved the trunk under
    // the branch, so there is nothing to rebase. An accepted row lands as it
    // always did. A row nobody submitted is nobody's to land.
    let list = |ts: &[&queue::Task]| -> String {
        ts.iter()
            .map(|t| format!("#{} [{}]", t.id, t.state.mark()))
            .collect::<Vec<_>>()
            .join("; ")
    };
    let open: Vec<_> = rows.iter().filter(|t| t.state == State::Open).collect();
    let review: Vec<_> = rows.iter().filter(|t| t.state == State::Review).collect();
    let mut closing = None;
    if force {
        if !open.is_empty() || !review.is_empty() {
            notices.push(format!(
                "ship: --force — shipping {} unaccepted task(s)",
                open.len() + review.len()
            ));
        }
    } else if !open.is_empty() {
        bail!(
            "never submitted: {} — whoever did the work runs `{tasks} submit <id> {}` (--force ships unreviewed)",
            list(&open),
            shell_word(&branch)
        );
    } else if review.len() > 1 {
        bail!(
            "{} name branch:{branch} — `{tasks} accept <id>` all but one, and ship closes that one",
            list(&review)
        );
    } else {
        closing = review.first().map(|t| t.id);
    }

    // --- preflight ------------------------------------------------------------------
    // `worktree_of` does not see a branch mid-rebase or bisect (its worktree
    // shows detached), and landing it deletes the ref under the operation
    // (#220). A safety check: --force does not skip it.
    wt::refuse_busy(repo, &branch, &["rebase", "bisect"], "ship again")?;
    // Landing moves the trunk, which the end of its own rebase then refuses.
    wt::refuse_busy(repo, trunk, &["rebase"], "ship again")?;
    let branch_wt = git::worktree_of(p, &branch)?;
    if let Some(w) = &branch_wt {
        // The primary worktree is not ours to remove: the ship would land, then
        // fail. Refusing here also keeps a rebase from rewriting its checkout.
        if w == p {
            // A trunk checked out elsewhere cannot be switched to.
            let to = match git::worktree_of(p, trunk)? {
                Some(_) => "--detach".to_string(),
                None => shell_word(trunk),
            };
            bail!(
                "{branch} is checked out in the primary worktree; `git switch {to}` there, `{} add {}`, then ship again",
                repo.cfg.cmd_wt,
                shell_word(&branch)
            );
        }
        wt::refuse_locked(w)?;
        let subs = git::submodules(w)?;
        if git::dirty_deep(w, &subs)? {
            if let Some(s) = git::dirty_only_in(w, &subs)? {
                bail!(
                    "{branch} has uncommitted files in its submodule {} (in {}); clean them there, then ship again",
                    s.path,
                    w.display()
                );
            }
            bail!(
                "{branch} has uncommitted files in {}; commit or clean them",
                w.display()
            );
        }
        // What the removal at the end checks, asked while refusing is still free.
        if let Some((path, why)) = wt::submodule_blocker(&subs, false)? {
            bail!(
                "submodule {} in {} has {why}; {} before shipping",
                path,
                git::esc_path(w),
                wt::blocker_fix(why)
            );
        }
        // Removing the worktree deletes its gitignored files too: an extraction's
        // output, a local database. Name them while refusing is still free.
        let doomed = ignored_files(repo, w)?;
        let nested = embedded_repos(repo, w)?;
        if !nested.is_empty() && !discard_ignored {
            let (list, them) = say_embedded(&nested);
            bail!(
                "removing {} would delete the {list}; or --discard-ignored to discard {them}",
                git::esc_path(w)
            );
        }
        if !doomed.is_empty() && !discard_ignored {
            let more = if doomed.len() > 5 {
                format!(" (+{} more)", doomed.len() - 5)
            } else {
                String::new()
            };
            bail!(
                "removing {} would delete ignored files: {}{more} — move them, add to worktrees.disposable, or --discard-ignored",
                w.display(),
                doomed
                    .iter()
                    .take(5)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }
    let trunk_wt = git::worktree_of(p, trunk)?;
    if let Some(w) = &trunk_wt {
        // Uncommitted queue rows are an expected state there, not a blocker; git
        // itself refuses the fast-forward if the branch touches that file.
        let dirt = git::tracked_changes(w)?;
        if dirt
            .lines()
            .any(|l| l.get(3..) != Some(repo.cfg.file.as_str()))
        {
            let ours = |n: &str| n == repo.cfg.file || n == repo.cfg.archive;
            match behind_refusal(repo) {
                Some(why) if dirt.lines().all(|l| l.get(3..).is_some_and(ours)) => bail!("{why}"),
                Some(why) => bail!(
                    "{} has uncommitted tracked changes; commit or stash those outside the queue before {trunk} can fast-forward; {why}",
                    w.display()
                ),
                None => bail!(
                    "{} has uncommitted tracked changes; commit or stash before {trunk} can fast-forward",
                    w.display()
                ),
            }
        }
    }

    // Before anything rewrites the branch, and again after a rebase has.
    let behind = !git::is_ancestor(p, trunk, &branch);
    // Behind only by queue commits is the ordinary state of a branch: its own
    // submit moved the trunk. A branch carries no queue changes, so replaying it
    // over them cannot conflict, and what lands is verified again afterwards —
    // so ship syncs without being asked, and only for that.
    let queue_ahead = behind && {
        let base = git::merge_base(p, trunk, &branch)?;
        let names = git::diff_names(p, &base, trunk)?;
        names
            .split('\0')
            .filter(|n| !n.is_empty())
            .all(|n| n == repo.cfg.file || n == repo.cfg.archive)
    };
    let sync = sync || queue_ahead;
    let mut v = Verify {
        force,
        quiet: behind && sync,
        closing,
        rebased: false,
    };
    let mut authorised = verify_reviewed(repo, &all, &rows, &branch, &v, &mut notices)?;
    if behind && !sync {
        bail!(
            "{branch} is behind {trunk}: `{} {} --sync`",
            repo.cfg.cmd_ship,
            shell_word(&branch)
        );
    }
    if behind && branch_wt.is_none() {
        bail!(
            "--sync needs a worktree for {branch}: `{} add {}`",
            repo.cfg.cmd_wt,
            shell_word(&branch)
        );
    }
    // Eligible: before the first write (a rebase, or the landing), the worktree
    // it removes once landed has to be removable. Under `--accepted` this stops
    // the run here, with every branch before it landed whole.
    if let Some(w) = &branch_wt {
        let removal = [crate::writable::Part::Removal(w.clone())];
        crate::writable::require(repo, &removal, rerun)?;
    }

    if matches!(rule, Some(ByRule::Probe)) {
        return Ok(());
    }
    // What the branch goes back to if what it would land is not what was checked.
    let mut rebased_from = None;
    if behind && let Some(w) = &branch_wt {
        crate::lint::say_note();
        if queue_ahead {
            println!("ship: {trunk} is ahead only by queue commits");
        }
        let before = git::rev(p, &format!("refs/heads/{branch}")).ok_or("cannot resolve branch")?;
        let o = match sync_upstream(repo, &all, &before)? {
            Some(up) => {
                println!(
                    "ship: rebasing {branch}'s own commits ({}..) onto {trunk}",
                    short(&up)
                );
                git::rebase_onto(w, trunk, &up)?
            }
            None => {
                println!("ship: rebasing {branch} onto {trunk}");
                git::rebase(w, trunk)?
            }
        };
        if !o.ok {
            if let Some(why) = rebase_refused(w, &o) {
                bail!(
                    "rebase onto {trunk} was refused in {}, {branch} is as it was: {why}",
                    git::esc_path(w)
                );
            }
            let _ = git::rebase_abort(w);
            if let Some(way) = crate::rebase::way_back(repo, &rows, &branch, w) {
                bail!("rebase onto {trunk} conflicts (aborted); to resolve it: {way}");
            }
            // No command of 5w's moves a branch and what is stacked on it.
            let stacked = crate::rebase::stacked_on(repo, &branch);
            if !stacked.is_empty() {
                bail!(
                    "rebase onto {trunk} conflicts (aborted), and {} on {branch}: the owner rebases {branch} by hand in {}, then each branch on it (`git rebase --onto {} {}` in its worktree) and so on up the stack, each from its parent's old tip, then re-review",
                    crate::rebase::stacked_are(&stacked),
                    git::esc_path(w),
                    shell_word(&branch),
                    short(&before)
                );
            }
            bail!(
                "rebase onto {trunk} conflicts (aborted); rebase by hand in {}, then re-review",
                w.display()
            );
        }
        rebased_from = Some((w.clone(), before.clone()));
        v.quiet = false;
        v.rebased = true;
        match verify_reviewed(repo, &all, &rows, &branch, &v, &mut notices) {
            Ok(a) => authorised = a,
            Err(e) => {
                // The rebase bought nothing; do not leave the branch rewritten.
                git::reset_hard(w, &before);
                bail!(
                    "{e}; {branch} is back at {} as it was before the rebase",
                    short(&before)
                );
            }
        }
    }

    let tip = git::rev(p, &format!("refs/heads/{branch}")).ok_or("cannot resolve branch")?;
    let trunk_sha = git::rev(p, &format!("refs/heads/{trunk}")).ok_or("cannot resolve trunk")?;

    // The record a close carries under the gate, built before anything moves:
    // after the fast-forward a refusal would leave the code landed.
    let gating = repo.cfg.gate_trunk || record;
    // The default under the gate is `--ff` (#140): a gated close is the commit
    // after the landing whatever the shape (below), so a squash would save only
    // the branch's extra commits, and cost a push of the reviewed commit it
    // leaves off the trunk before the trunk itself goes through.
    let squash = squash.unwrap_or(!gating);
    // Folding the close into the landing (#36, #136): only a squash can, since
    // a fast-forward lands a commit that already exists and cannot be given a
    // queue edit. Not under the gate either — there the record is by definition
    // the commit after the landing, carrying `Landed: <base>..<its parent>`,
    // and a commit cannot name itself. So the gate keeps two, which is what it
    // asks for; ungated, a task costs the trunk one commit (`lint::is_landing`).
    // And only a close lint can check: the row's `submitted:` landing as is or
    // rebased, not a change that landed under another task (`landed_under`),
    // which closes after the landing as before.
    let folding = squash
        && !gating
        && closing.is_some_and(|id| {
            rows.iter()
                .find(|t| t.id == id)
                .and_then(|t| t.submitted.as_deref())
                .and_then(|s| crate::lint::same_change(repo, Some(&trunk_sha), &tip, s, &all))
                == Some(true)
        });

    // --- squash: build the commit, move nothing yet --------------------------------------
    let mut land = tip.clone();
    let mut folded = false;
    if squash {
        let count: usize = git::count(p, &format!("{trunk_sha}..{tip}"))?
            .parse()
            .unwrap_or(0);
        // One commit is squashed too when the close can fold into it: rebuilt on
        // the same parent with the queue edit in its tree. Otherwise a single
        // commit lands as it is.
        if count > 1 || (count == 1 && folding) {
            // Parent the squash on the exact trunk commit the branch was verified
            // against, by sha. Squashing onto `main` by name after main moved is
            // how a squash silently reverts what main gained.
            if git::merge_base(p, &trunk_sha, &tip)? != trunk_sha {
                bail!("{trunk} moved during the ship; run it again");
            }
            let msg = match &message {
                Some(m) => m.clone(),
                None => compose(p, &trunk_sha, &tip)?,
            };
            let msg = match by {
                Some(_) => format!("{}\n\n{}", msg.trim_end(), crate::rule::trailer()),
                None => msg,
            };
            let first = git::rev_list_reverse(p, &format!("{trunk_sha}..{tip}"))?;
            let first = first.lines().next().unwrap_or(&tip).to_string();
            let who = git::author_of(p, &first)?;
            let mut who = who.lines();
            let (an, ae, ad) = (
                who.next().unwrap_or(""),
                who.next().unwrap_or(""),
                who.next().unwrap_or(""),
            );
            let mut tree = git::tree_of(p, &tip)?;
            // The close goes in this tree, not in a commit after it: one commit
            // that lands the change and closes the row it belongs to.
            if folding && let Some(id) = closing {
                // No trailer: folding is only for an ungated ship, and the
                // trailer is the gate's record.
                let edit = crate::tasks::accept_one(repo, id, Some(&tip), false, None, true, by)?;
                if let Some((q, a)) = edit {
                    tree = git::tree_with(
                        p,
                        &repo.common,
                        &tree,
                        &[(&repo.cfg.file, &q), (&repo.cfg.archive, &a)],
                    )?;
                    folded = true;
                }
            }
            land = git::commit_tree(
                p,
                &tree,
                &trunk_sha,
                &msg,
                &[
                    ("GIT_AUTHOR_NAME", an),
                    ("GIT_AUTHOR_EMAIL", ae),
                    ("GIT_AUTHOR_DATE", ad),
                ],
            )?;
        }
    }

    if let Some(ByRule::Checked(c)) = rule
        && !crate::rule::same_code(repo, c, &land)?
    {
        if let Some((w, before)) = &rebased_from {
            git::reset_hard(w, before);
        }
        bail!(
            "what would land is not what the check passed on ({trunk} moved?); nothing landed — run it again"
        );
    }

    let trailer = match closing.is_some() && gating {
        true => Some(format!(
            "Landed: {trunk_sha}..{land}\nChange: {}",
            git::change_id(p, &trunk_sha, &land)?
        )),
        false => None,
    };

    // --- fast-forward first: until it succeeds nothing has changed ------------------------
    crate::lint::say_note();
    let ff = match &trunk_wt {
        Some(w) => git::ff_merge(w, &land).and_then(|o| {
            if o.ok {
                Ok(())
            } else {
                Err(o.stderr.trim().to_string())
            }
        }),
        None => git::update_ref(
            p,
            &format!("refs/heads/{trunk}"),
            &land,
            &trunk_sha,
            &format!("5w ship {branch}"),
        ),
    };
    if let Err(e) = ff {
        if let Some(why) = behind_refusal(repo) {
            // Git's advice is to commit the file, which would undo what it missed.
            // Its lines come joined (`one_line`).
            let reason: Vec<&str> = e
                .split("; ")
                .filter(|l| !l.starts_with("Please commit your changes") && *l != "Aborting")
                .collect();
            bail!(
                "fast-forward of {trunk} to {branch} failed; nothing was changed: {} — {why}",
                reason.join("; ")
            );
        }
        bail!("fast-forward of {trunk} to {branch} failed; nothing was changed: {e}");
    }
    // Said once it has landed: a refusal before this must stand alone.
    for n in &notices {
        eprintln!("{n}");
    }
    if land != tip {
        println!("ship: squashed into {}", short(&land));
    }
    let mut landed = land.clone();
    if let (true, Some(id)) = (folded, closing) {
        // The close is in the landing: nothing to commit after it. The review
        // ref ends here rather than inside the accept, because until the
        // fast-forward above it was still in flight. After a rebase the close
        // records the rebased tip, which the squash leaves off the trunk: the
        // review carries it first, or nothing can check the close (#162).
        if let Err(e) = crate::review::carry(repo, id, &tip) {
            eprintln!(
                "warning: #{id}'s review does not carry {} ({e}); a check of the close fails until it does",
                short(&tip)
            );
        }
        crate::tasks::end_review_after_landing(repo, id);
        println!(
            "  #{id} accepted at {} — closed in the landing",
            short(&tip)
        );
        // A server's hook checks the close against the task's review, which
        // carries the reviewed commit the squash left off the trunk: it has to
        // be there before the trunk is.
        if let Some(remote) = git::push_remote(p, trunk) {
            println!(
                "  push the review first, then {trunk}: {0} {1} && {0} {2}",
                crate::review::push_command(&remote),
                crate::review::log_ref_name(id),
                shell_word(trunk)
            );
        }
    } else if let Some(id) = closing {
        // The close goes on top of the code, so the trunk never moved under the
        // branch and what it records as reviewed is on the trunk. Under the gate
        // this very commit is the landing record: one commit, not two.
        match crate::tasks::accept_one(repo, id, Some(&tip), false, trailer.as_deref(), false, by) {
            Ok(_) => {
                landed = git::rev(p, &format!("refs/heads/{trunk}")).unwrap_or(landed);
                if gating && !git::is_ancestor(p, &tip, &land) {
                    println!(
                        "ship: the server needs #{id}'s reviewed commit: keep its branch pushed, or `git push <remote> {} {tip}:refs/5w/reviewed/{id}`",
                        shell_word(trunk)
                    );
                }
            }
            Err(e) => eprintln!(
                "ship: {branch} landed, but #{id} did not close ({e}); `{tasks} accept {id} --at {}`{}",
                short(&tip),
                match gating {
                    true => format!(
                        " — a push of {trunk} is refused until it does (README: gate_trunk)"
                    ),
                    false => String::new(),
                }
            ),
        }
    } else if gating {
        match &authorised {
            Some((id, reviewed)) => match record_landing(repo, *id, &trunk_sha, &land) {
                Ok(r) => {
                    landed = r;
                    println!("ship: landing of #{id} recorded ({})", short(&landed));
                    if !git::is_ancestor(p, reviewed, &land) {
                        println!(
                            "ship: the server needs #{id}'s reviewed commit: keep its branch pushed, or `git push <remote> {} {reviewed}:refs/5w/reviewed/{id}`",
                            shell_word(trunk)
                        );
                    }
                }
                Err(e) => eprintln!(
                    "ship: {branch} landed, but its landing record did not commit ({e}); a push of {trunk} is refused until one does (README: gate_trunk)"
                ),
            },
            None => eprintln!(
                "ship: no review authorised {branch}, so no landing is recorded; gate_trunk refuses a push of {trunk}"
            ),
        }
    }

    // --- landed. Now tidy: the worktree, then the branch. ---------------------------------
    if branch_wt.is_some()
        && let Err(e) = wt::remove(repo, &branch, false, discard_ignored)
    {
        bail!(
            "{branch} landed on {trunk}, but its worktree could not be removed ({e}); `{} rm {}` then `{}`",
            repo.cfg.cmd_wt,
            shell_word(&branch),
            wt::delete_ref_command(&branch, &tip)
        );
    }

    // Children of the shipped branch now stack on the trunk.
    for child in wt::children(repo, &branch) {
        // Best-effort: a read-only `.git/config` must not undo a landing.
        match git::config_set(p, &format!("git-town-branch.{child}.parent"), trunk) {
            Ok(()) => println!("ship: {child} now stacks on {trunk}"),
            Err(_) => println!(
                "ship: {}",
                wt::config_unwritable(
                    repo,
                    &format!("{child}'s parent"),
                    &wt::reparenting(&child, trunk)
                )
            ),
        }
    }
    // Not `git branch -D`: that also rewrites `.git/config`, which may be read-only.
    git::delete_branch_at(p, &branch, &tip).map_err(|e| {
        format!(
            "{branch} landed on {trunk}, but its branch was not deleted ({e}); `{}`",
            wt::delete_ref_command(&branch, &tip)
        )
    })?;
    git::config_remove_section(p, &format!("git-town-branch.{branch}"));
    print!(
        "\nship: {branch} is on {trunk} ({}..{})\n",
        short(&trunk_sha),
        short(&landed)
    );
    Ok(())
}

/// Why the trunk checkout cannot take a landing where its queue is behind the
/// trunk, with 5w's fix: a commit there, as git advises, would undo queue edits.
fn behind_refusal(repo: &Repo) -> Option<String> {
    let b = crate::store::behind(repo, false)?;
    if b.settle {
        return Some(format!(
            "{} — {}; commit that, then ship again",
            b.what, b.remedy
        ));
    }
    Some(format!(
        "{}; do not commit it there, that undoes what it missed — {}, then ship again",
        b.what, b.remedy
    ))
}

/// The landing record `gate_trunk` asks for: an empty commit on the landed tip
/// naming the task, the range and its change id, moved onto the trunk only if
/// the trunk is still at `land`.
fn record_landing(repo: &Repo, id: u64, base: &str, land: &str) -> Res<String> {
    let p = &repo.primary;
    let change = git::change_id(p, base, land)?;
    let tree = git::tree_of(p, land)?;
    let msg = format!(
        "{}: land #{id}\n\nLanded: {base}..{land}\nChange: {change}",
        repo.cfg.commit_prefix
    );
    let r = git::commit_tree(p, &tree, land, &msg, &[])?;
    git::update_ref(
        p,
        &format!("refs/heads/{}", repo.trunk),
        &r,
        land,
        &format!("5w ship: land #{id}"),
    )?;
    Ok(r)
}

fn compose(p: &std::path::Path, base: &str, tip: &str) -> Res<String> {
    let log = git::log_shas(p, &format!("{base}..{tip}"))?;
    let shas: Vec<&str> = log.lines().collect();
    let first = git::message_of(p, shas[0])?;
    let mut msg = first.trim_end().to_string();
    let rest: Vec<String> = shas[1..]
        .iter()
        .filter_map(|s| git::subject_opt(p, s))
        .collect();
    if !rest.is_empty() {
        msg += "\n\nSquashed:\n";
        for s in rest {
            msg += &format!("- {s}\n");
        }
    }
    Ok(msg)
}

/// Gitignored files in a worktree that removing it would delete: not the
/// symlinks `wt` made, not anything in a `worktrees.disposable` directory, not a
/// sandbox's empty placeholders.
pub fn ignored_files(repo: &Repo, w: &std::path::Path) -> Res<Vec<String>> {
    let out = git::status_with_ignored(w)?;
    Ok(out
        .lines()
        .filter_map(|l| l.strip_prefix("!! "))
        .filter(|f| !repo.cfg.disposable.iter().any(|d| in_disposable(d, f)))
        .filter(|f| {
            let at = w.join(f.trim_end_matches('/'));
            !at.is_symlink() && !git::placeholder(&at)
        })
        .map(String::from)
        .collect())
}

/// Whether `path`, as git status lists it (a directory ends in `/`), is in the
/// directory a `worktrees.disposable` entry names: a bare name at any depth, an
/// entry with a slash from the worktree's root. Whole components only, and a
/// file is never the directory: `build` covers neither a file `build` nor
/// `build2/`.
fn in_disposable(entry: &str, path: &str) -> bool {
    let entry = entry.trim_end_matches('/');
    let Some((dirs, _)) = path.rsplit_once('/') else {
        return false;
    };
    let mut dirs = dirs.split('/');
    if entry.is_empty() {
        false
    } else if entry.contains('/') {
        entry.split('/').all(|e| dirs.next() == Some(e))
    } else {
        dirs.any(|d| d == entry)
    }
}

/// `embedded_repos` in a refusal, five of them at most: `embedded repository a/
/// (...)`, and `it` or `them`.
pub fn say_embedded(repos: &[String]) -> (String, &'static str) {
    let (noun, them) = match repos.len() {
        1 => ("repository", "it"),
        _ => ("repositories", "them"),
    };
    let more = match repos.len().saturating_sub(5) {
        0 => String::new(),
        n => format!(" (+{n} more)"),
    };
    let shown = repos[..repos.len().min(5)].join(", ");
    (format!("embedded {noun} {shown}{more}"), them)
}

/// Repositories nested in a worktree (an embedded repository, a former submodule
/// git no longer tracks, a bare one), each as its printable
/// name and what keeps it (`git::embedded_way_out`): removing the worktree deletes
/// their history too. Not those under a `worktrees.disposable` name, as
/// `ignored_files`.
pub fn embedded_repos(repo: &Repo, w: &std::path::Path) -> Res<Vec<String>> {
    let disposable = |f: &[u8]| {
        let f = String::from_utf8_lossy(f);
        repo.cfg.disposable.iter().any(|d| in_disposable(d, &f))
    };
    Ok(git::embedded_repos(w, disposable)?
        .iter()
        .map(|f| {
            format!(
                "{} ({})",
                git::esc_bytes(&f.path),
                git::embedded_way_out(w, f)
            )
        })
        .collect())
}

/// How `verify_reviewed` runs: `force` notes what it would otherwise refuse,
/// `quiet` says the checks again after a rebase without repeating their lines,
/// and `closing` is the one submitted row this ship will accept.
struct Verify {
    force: bool,
    quiet: bool,
    closing: Option<u64>,
    /// The check after `--sync`'s rebase, which a refusal rolls back: the
    /// rebased commit is what there is to read and accept.
    rebased: bool,
}

/// The task that sent `branch` back and has since moved to another, with the
/// branch it names now: no row names `branch` any more, but its last review
/// said no. Read from every round, since the reject stops being the task's last
/// event once the new branch is submitted, and leaves the live ref at the close.
fn rejected_and_moved(
    logs: &HashMap<u64, Vec<crate::review::Event>>,
    all: &[queue::Task],
    branch: &str,
) -> Option<(u64, String)> {
    all.iter().find_map(|t| {
        let now = t.branch.as_deref().filter(|b| *b != branch)?;
        let last = logs
            .get(&t.id)?
            .iter()
            .rfind(|e| e.branch.as_deref() == Some(branch))?;
        (last.kind == crate::review::Kind::Reject).then(|| (t.id, now.to_string()))
    })
}

/// The reviewed change is the change that lands: compare what the branch adds
/// now with what it added at the reviewed commit (`git::change_id`), so a clean
/// rebase passes and anything added or altered after the review does not.
/// Returns the task and reviewed commit a review authorised the branch by, if any.
fn verify_reviewed(
    repo: &Repo,
    all: &[queue::Task],
    rows: &[queue::Task],
    branch: &str,
    v: &Verify,
    notices: &mut Vec<String>,
) -> Res<Option<(u64, String)>> {
    let &Verify {
        force,
        quiet,
        closing,
        rebased,
    } = v;
    let p = &repo.primary;
    let trunk = &repo.trunk;
    let tasks = &repo.cfg.cmd_tasks;
    let tip = git::rev(p, &format!("refs/heads/{branch}")).ok_or("cannot resolve branch")?;
    // What a refusal names to read and accept: the branch, or after `--sync`
    // the rebased commit, since the refusal puts the branch back.
    let (at, then) = match rebased {
        true => (tip[..12].to_string(), "ship --sync"),
        false => (branch.to_string(), "ship"),
    };
    // Pasted: `at` as a word, and the range up to it as one.
    let upto = |from: &str| shell_word(&format!("{from}{at}"));
    let at_w = shell_word(&at);
    macro_rules! say { ($($t:tt)*) => { if !quiet { println!($($t)*) } } }
    // A --force notice waits for the ship to land, and is said once across the
    // checks before and after a rebase.
    let mut authorised = None;
    let mut note = |n: String| {
        if !notices.contains(&n) {
            notices.push(n);
        }
    };
    // The rows that authorise this landing: every accepted one, and the one
    // ship is about to close. A submitted row ship will *not* close — --force
    // through the gate — authorises nothing: a landing record naming a row that
    // is still `[~]` is one the server refuses, and the trunk it reached could
    // then not be pushed at all.
    for t in rows
        .iter()
        .filter(|t| t.state == State::Done || Some(t.id) == closing)
    {
        // An accepted row is held to the commit it recorded as reviewed; the one
        // being closed, to what was submitted. Either way the change that lands
        // is the change that was read, and the row records what landed it.
        let pending = t.state == State::Review;
        let how = |what: &str| match pending {
            true => format!("closing #{} as submitted at {what}", t.id),
            false => format!("authorised by #{} via:review at {what}", t.id),
        };
        match if pending { &t.submitted } else { &t.reviewed } {
            None if pending => say!("ship: closing #{} (no submitted commit recorded)", t.id),
            None => say!(
                "ship: authorised by #{} via:{} (no reviewed commit recorded)",
                t.id,
                t.via.as_deref().unwrap_or("unrecorded")
            ),
            Some(r) => {
                let why = match git::recorded(p, r) {
                    git::Recorded::Commit(c) if c == tip => {
                        say!("ship: {}", how(short(r)));
                        authorised.get_or_insert((t.id, c));
                        continue;
                    }
                    git::Recorded::Commit(c) => Ok(c),
                    git::Recorded::Missing => Err("no longer exists"),
                    git::Recorded::Ambiguous => {
                        Err("is ambiguous: more than one commit starts with it")
                    }
                    git::Recorded::Invalid => Err("is not a commit name (7 or more hex digits)"),
                };
                let reviewed = match why {
                    Ok(c) => c,
                    Err(why) if force => {
                        note(format!(
                            "ship: #{}'s {}:{} {why}; --force",
                            t.id,
                            if pending { "submitted" } else { "reviewed" },
                            short(r)
                        ));
                        continue;
                    }
                    Err(why) => bail!(
                        "#{} was {} at {}, which {why}; re-read {branch}, then `{tasks} accept {} --force --at {}`",
                        t.id,
                        if pending { "submitted" } else { "reviewed" },
                        short(r),
                        t.id,
                        shell_word(branch)
                    ),
                };
                let now = git::change_id(p, trunk, &tip)?;
                let was = git::change_id(p, trunk, &reviewed)?;
                // What a close records as reviewed is the commit that lands,
                // not the older one it was read at: after a rebase that is the
                // tip, and it is on the trunk the moment the close commits.
                let record = match pending {
                    true => tip.clone(),
                    false => reviewed.clone(),
                };
                if now == was {
                    authorised.get_or_insert((t.id, record.clone()));
                    say!("ship: {} (rebased since; same change)", how(short(r)));
                } else if let Some(under) = landed_under(repo, all, &reviewed, &now, trunk, true)? {
                    authorised.get_or_insert((t.id, record.clone()));
                    say!(
                        "ship: {} (on #{under}, which landed; same change)",
                        how(short(r))
                    );
                } else if quiet && !git::is_ancestor(p, &reviewed, &tip) {
                    // Before `--sync`'s rebase, a commit off the branch — the
                    // rebased one a refused `--sync` named, re-accepted — is
                    // judged by the check after it, which puts a refusal back.
                } else if force {
                    note(format!(
                        "ship: #{}'s branch changed since {} at {}; --force",
                        t.id,
                        if pending {
                            "it was submitted"
                        } else {
                            "review"
                        },
                        short(r)
                    ));
                } else if pending {
                    // Commits added or rewritten after the submit were never
                    // read: land them only once someone has, and says so.
                    let what = match git::is_ancestor(p, &reviewed, &tip) {
                        true => format!(
                            "gained commits after #{} was submitted at {} (`git log {}`)",
                            t.id,
                            short(r),
                            upto(&format!("{r}.."))
                        ),
                        false => format!(
                            "is not the change #{} submitted at {} (`git range-diff {} {}`)",
                            t.id,
                            short(r),
                            shell_word(&format!("{trunk}...{r}")),
                            upto(&format!("{trunk}..."))
                        ),
                    };
                    bail!(
                        "{branch} {what}; once read, `{tasks} accept {id} --at {at_w}`, then {then}",
                        id = t.id
                    );
                } else {
                    // An accepted row whose branch has not landed is read again
                    // and re-accepted in one step (`accept --at`, #153).
                    bail!(
                        "{branch} is not the change #{} accepted at {} (`git range-diff {} {}`); once read, `{tasks} accept {id} --at {at_w}`, then {then}",
                        t.id,
                        short(r),
                        shell_word(&format!("{trunk}...{r}")),
                        upto(&format!("{trunk}...")),
                        id = t.id
                    );
                }
            }
        }
    }

    Ok(authorised)
}

/// A stacked branch was reviewed on top of its parent, so what it added then
/// includes the parent's change; once the parent has landed (rebased, or
/// squashed) that no longer compares. The parent's accepted row records the
/// commit reviewed under it: when that commit is below the reviewed one, its
/// branch is gone, and the trunk holds that commit's version of every path the
/// parent changed, the change to compare is what the branch added on top of it.
/// Returns the parent task's id when that change is `now`. `trunk` is where the
/// parent must have landed; `gone`: its branch must be gone too (a server that
/// judges a push keeps branches, and relies on the paths alone).
pub fn landed_under(
    repo: &Repo,
    all: &[queue::Task],
    reviewed: &str,
    now: &str,
    trunk: &str,
    gone: bool,
) -> Res<Option<u64>> {
    for (id, base) in landed_parents(repo, all, reviewed, trunk, gone)? {
        if git::change_id(&repo.primary, &base, reviewed)? == now {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

/// Accepted parents of `commit` that have landed: (task id, the parent's commit below
/// `commit`) for each accepted row whose branch is gone. That commit is the row's
/// reviewed one, or, for a parent rebased as it shipped, the submitted one, which is
/// what `commit` sits on. It is not on the trunk, and the trunk holds its version
/// of every path it changed; or the submitted one is the same change as the
/// reviewed one, whose paths the trunk so holds. Landed by `--ff`, the reviewed one
/// is on the trunk itself, and its change is the last commits up to it, as many as
/// the submitted one added.
pub(crate) fn landed_parents(
    repo: &Repo,
    all: &[queue::Task],
    commit: &str,
    trunk: &str,
    gone: bool,
) -> Res<Vec<(u64, String)>> {
    let p = &repo.primary;
    // Names are compared here, never handed back to git: as pathspecs a
    // quoted non-ASCII name or a `:`-magic name would match nothing and pass.
    // Submodules are listed whatever diff.ignoreSubmodules says.
    let names = |from: &str, to: &str| -> Res<HashSet<String>> {
        let o = git::diff_names(p, from, to)?;
        Ok(o.split('\0')
            .filter(|n| !n.is_empty())
            .map(String::from)
            .collect())
    };
    // Off the trunk, which holds what it changed.
    let held = |base: &str| -> Res<bool> {
        if git::is_ancestor(p, base, trunk) {
            return Ok(false);
        }
        let Some(mb) = git::merge_base_opt(p, trunk, base) else {
            return Ok(false);
        };
        let changed = names(&mb, base)?;
        Ok(changed.is_empty() || names(base, trunk)?.is_disjoint(&changed))
    };
    let below = |r: &str| match git::recorded(p, r) {
        git::Recorded::Commit(c) if c != commit && git::is_ancestor(p, &c, commit) => Some(c),
        _ => None,
    };
    let mut found = Vec::new();
    for t in all.iter().filter(|t| t.state == State::Done) {
        let (Some(r), Some(b)) = (&t.reviewed, &t.branch) else {
            continue;
        };
        if gone && git::branch_exists(p, b) {
            continue;
        }
        if let Some(base) = below(r) {
            if held(&base)? {
                found.push((t.id, base));
            }
            continue;
        }
        let Some(base) = t
            .submitted
            .as_ref()
            .filter(|s| *s != r)
            .and_then(|s| below(s))
        else {
            continue;
        };
        let rebased = || -> Res<bool> {
            let git::Recorded::Commit(r) = git::recorded(p, r) else {
                return Ok(false);
            };
            if git::is_ancestor(p, &base, trunk) {
                return Ok(false);
            }
            // Below `commit` by one parent at least, so each of these ends.
            if !git::is_ancestor(p, &r, trunk) {
                return Ok(held(&r)?
                    && crate::lint::same_change(repo, Some(trunk), &r, &base, all) == Some(true));
            }
            let landed_from = |from: &str| -> Res<bool> {
                let n = git::count(p, &format!("{from}..{base}"))?;
                let Some(onto) = git::rev(p, &format!("{r}~{n}")) else {
                    return Ok(false);
                };
                Ok(names(&r, trunk)?.is_disjoint(&names(&onto, &r)?)
                    && git::change_id(p, from, &base)? == git::change_id(p, &onto, &r)?)
            };
            // What the submitted one added starts where it left the trunk, or at the
            // parent it was stacked on, landed too: asked second, as it asks all this
            // of each row below again.
            if let Some(mb) = git::merge_base_opt(p, &r, &base)
                && landed_from(&mb)?
            {
                return Ok(true);
            }
            for (_, cut) in landed_parents(repo, all, &base, trunk, false)? {
                if landed_from(&cut)? {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        if held(&base)? || rebased()? {
            found.push((t.id, base));
        }
    }
    Ok(found)
}

/// Git's reason when a rebase it was asked to start in `w` failed with no conflict:
/// refused at the start, or stopped at a commit, over an untracked file in the
/// way (a sandbox's placeholder, which the checks before it pass over). What had
/// begun is aborted. None: it stopped at a conflict, and is still open.
pub(crate) fn rebase_refused(w: &Path, o: &git::Out) -> Option<String> {
    let begun = git::worktree_git_dir(w).map_or(true, |g| {
        ["rebase-merge", "rebase-apply"]
            .iter()
            .any(|d| g.join(d).exists())
    });
    if begun && !o.stderr.contains("would be overwritten by") {
        return None;
    }
    if begun {
        let _ = git::rebase_abort(w);
    }
    Some(git::esc_text(&crate::util::one_line(&o.stderr)))
}

/// Where `--sync` rebases `branch` from: the commit it holds of the nearest
/// accepted parent that has landed (`landed_parents`), so only the branch's own
/// commits are replayed — a parent landed squashed, or rebased as it
/// shipped, is not on the trunk as the commits the branch holds, and replaying
/// those conflicts with itself. None: rebase as plain `git rebase <trunk>` does.
///
/// The reviewed or submitted commit, not a remembered tip or a merge-base: it is in the
/// committed queue rather than local config, it is the very commit the gate
/// compares the branch's change against, and a merge-base with a branch that is
/// gone cannot be computed. A parent that did not land is never cut away here.
pub(crate) fn sync_upstream(repo: &Repo, all: &[queue::Task], tip: &str) -> Res<Option<String>> {
    let p = &repo.primary;
    let bases: Vec<String> = landed_parents(repo, all, tip, &repo.trunk, true)?
        .into_iter()
        .map(|(_, b)| b)
        .collect();
    // The nearest: no other landed parent sits above it.
    Ok(bases
        .iter()
        .find(|b| {
            !bases
                .iter()
                .any(|o| o != *b && git::is_ancestor(p, b.as_str(), o))
        })
        .cloned())
}
