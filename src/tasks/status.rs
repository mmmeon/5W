//! `5w status` — open and submitted rows by who they wait on, and what git
//! holds of each one's branch. Read afresh from git and the queue: it knows
//! nothing of whether anyone is at work.

use super::{Opts, Q, ids_str, js, opts, suggested_branch};
use crate::git;
use crate::queue::{State, Task};
use crate::store::Repo;
use crate::util::Res;
use std::path::PathBuf;

/// Files named per dirty worktree in text; `--json` names every one.
const NAMED: usize = 3;

#[derive(Clone, Copy, PartialEq)]
enum Group {
    NeedsYou,
    InMotion,
    OnDeck,
    /// In `--json` and `--ids`; text gives these one line of ids.
    Blocked,
}

impl Group {
    const ALL: [Group; 4] = [
        Group::NeedsYou,
        Group::InMotion,
        Group::OnDeck,
        Group::Blocked,
    ];

    fn title(self) -> &'static str {
        match self {
            Group::NeedsYou => "NEEDS YOU",
            Group::InMotion => "IN MOTION",
            Group::OnDeck => "ON DECK",
            Group::Blocked => "BLOCKED",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Group::NeedsYou => "needs_you",
            Group::InMotion => "in_motion",
            Group::OnDeck => "on_deck",
            Group::Blocked => "blocked",
        }
    }
}

/// What the last review event says of a branch.
enum Review {
    None,
    Rejected,
    /// Submitted, and the commits since; `None` when that cannot be counted.
    Submitted(Option<u64>),
    /// Submitted, at what names no one commit: moved or not, nothing says.
    Unclear,
}

impl Review {
    fn fact(&self) -> Option<String> {
        match self {
            Review::None => None,
            Review::Rejected => Some("sent back".into()),
            Review::Submitted(Some(0)) => Some("submitted".into()),
            Review::Submitted(Some(n)) => Some(format!("submitted, moved since (+{n} commits)")),
            Review::Submitted(None) => Some("submitted, moved since".into()),
            Review::Unclear => Some("submitted, cannot tell if moved".into()),
        }
    }
}

/// A task's branch as git has it.
struct Branch {
    name: String,
    tip: String,
    ahead: Option<u64>,
    behind: Option<u64>,
    /// Committer time of the tip.
    committed: Option<i64>,
    worktree: Option<PathBuf>,
    /// Changed and untracked files, escaped; `None` with no worktree to ask, or
    /// one git could not read.
    dirty: Option<Vec<String>>,
    review: Review,
}

impl Branch {
    /// Every commit is on the trunk, and it had some: one submitted, or one
    /// taken in by a merge. A branch just cut has none of its own either.
    fn merged(&self, repo: &Repo) -> bool {
        self.ahead == Some(0)
            && (!matches!(self.review, Review::None)
                || !git::on_first_parents(&repo.primary, &self.tip, &repo.trunk))
    }

    fn facts(&self, repo: &Repo, now: i64) -> Vec<String> {
        let mut v = vec![match self.ahead {
            _ if self.merged(repo) => "merged".to_string(),
            Some(0) => "no commits".to_string(),
            Some(n) => format!("{n} ahead, not merged"),
            None => format!("not comparable with {}", repo.trunk),
        }];
        if let Some(n) = self.behind.filter(|n| *n > 0) {
            v.push(format!("{n} behind"));
        }
        if self.worktree.is_some() && self.dirty.is_none() {
            v.push("dirty: unknown, git could not read its worktree".into());
        }
        if let Some(files) = self.dirty.as_ref().filter(|f| !f.is_empty()) {
            let more = match files.len() {
                n if n > NAMED => format!(" (+{} more)", n - NAMED),
                _ => String::new(),
            };
            let named: Vec<&str> = files.iter().take(NAMED).map(|f| f.as_str()).collect();
            v.push(format!("dirty: {}{more}", named.join(", ")));
        }
        if let Some(t) = self.committed {
            v.push(format!("last commit {} ago", age(now - t)));
        }
        v.extend(self.review.fact());
        v
    }

    fn json(&self, repo: &Repo) -> String {
        let num = |n: Option<u64>| n.map_or("null".into(), |n| n.to_string());
        let (review, moved, since) = match self.review {
            Review::None => ("null", "null", None),
            Review::Rejected => ("\"rejected\"", "null", None),
            Review::Submitted(Some(0)) => ("\"submitted\"", "false", Some(0)),
            Review::Submitted(n) => ("\"submitted\"", "true", n),
            Review::Unclear => ("\"submitted\"", "null", None),
        };
        let dirty = self.dirty.as_ref().map_or("null".into(), |files| {
            let files: Vec<String> = files.iter().map(|f| js(f)).collect();
            format!("[{}]", files.join(","))
        });
        format!(
            "{{\"name\":{},\"tip\":{},\"ahead\":{},\"behind\":{},\"merged\":{},\"committed\":{},\"worktree\":{},\"dirty\":{dirty},\"review\":{review},\"moved\":{moved},\"since\":{}}}",
            js(&self.name),
            js(&self.tip),
            num(self.ahead),
            num(self.behind),
            self.merged(repo),
            self.committed.map_or("null".into(), |t| t.to_string()),
            self.worktree
                .as_ref()
                .map_or("null".into(), |w| js(&git::esc_path(w))),
            num(since),
        )
    }
}

/// `40s`, `12m`, `3h`, `2d`: one unit is enough to see what has gone quiet.
fn age(secs: i64) -> String {
    match secs.max(0) {
        s if s < 60 => format!("{s}s"),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86400),
    }
}

/// The branch the row names, else the one its brief suggests, when it exists.
fn branch_of(q: &Q, t: &Task, wts: &[git::Worktree]) -> Option<Branch> {
    let p = &q.repo.primary;
    let name = t.branch.clone().unwrap_or_else(|| suggested_branch(t));
    let full = format!("refs/heads/{name}");
    let tip = git::rev(p, &full)?;
    let trunk = format!("refs/heads/{}", q.repo.trunk);
    let count = |a: &str, b: &str| {
        git::count_opt(p, &format!("{a}..{b}")).and_then(|n| n.trim().parse::<u64>().ok())
    };
    let worktree = wts
        .iter()
        .find(|w| w.branch.as_deref() == Some(name.as_str()) && w.path.is_dir())
        .map(|w| w.path.clone());
    let review = match (t.state, &t.rework, &t.submitted) {
        (State::Review, _, sub) => match sub.as_ref().map(|sub| git::recorded(p, sub)) {
            // Rewritten since, the submitted commit is no ancestor: how many
            // commits it moved by says nothing.
            Some(git::Recorded::Commit(c)) if git::is_ancestor(p, &c, &tip) => {
                Review::Submitted(count(&c, &tip))
            }
            // Nor does a hand-written row that records no commit.
            None | Some(git::Recorded::Ambiguous | git::Recorded::Invalid) => Review::Unclear,
            _ => Review::Submitted(None),
        },
        (_, Some(_), _) => Review::Rejected,
        _ => Review::None,
    };
    Some(Branch {
        ahead: count(&trunk, &full),
        behind: count(&full, &trunk),
        committed: git::commit_time(p, &tip)
            .ok()
            .and_then(|t| t.trim().parse().ok()),
        dirty: worktree.as_ref().and_then(|w| git::dirty_paths(w).ok()),
        worktree,
        review,
        name,
        tip,
    })
}

pub(super) fn run(repo: &Repo, args: &[String]) -> Res<()> {
    let o: Opts = opts(args)?;
    let q = Q::load(repo)?;
    let wts = git::worktrees(&repo.primary)?;
    let mut rows: Vec<(Group, &Task, Option<Branch>)> = Vec::new();
    for t in &q.tasks {
        if t.state == State::Done || !q.matches(t, &o) {
            continue;
        }
        let branch = branch_of(&q, t, &wts);
        let group = if t.state == State::Review {
            Group::NeedsYou
        } else if !q.unmet(t).is_empty() && branch.is_none() {
            Group::Blocked
        } else if !q.delegable(t) {
            Group::NeedsYou
        } else if branch.is_some() {
            Group::InMotion
        } else {
            Group::OnDeck
        };
        rows.push((group, t, branch));
    }
    rows.sort_by_key(|(g, t, _)| {
        let at = Group::ALL.iter().position(|x| x == g);
        // What is submitted holds a branch up, so it comes before a question.
        (at, t.state != State::Review, t.level.unwrap_or(9), t.id)
    });
    // Counted before --limit cuts the rows.
    let counts = Group::ALL.map(|g| rows.iter().filter(|r| r.0 == g).count());
    let mut blocked = Vec::new();
    if !o.ids && !o.json {
        rows.retain(|r| {
            r.0 != Group::Blocked || {
                blocked.push(r.1.id);
                false
            }
        });
    }
    let total = rows.len();
    rows.truncate(o.limit.unwrap_or(total));
    if o.ids {
        rows.iter().for_each(|(_, t, _)| println!("{}", t.id));
        return Ok(());
    }
    if o.json {
        for (g, t, b) in &rows {
            let j = q.json(t, o.full, false);
            println!(
                "{},\"group\":\"{}\",\"git\":{}}}",
                &j[..j.len() - 1],
                g.key(),
                b.as_ref().map_or("null".into(), |b| b.json(repo))
            );
        }
        return Ok(());
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    for (g, n) in Group::ALL.into_iter().zip(counts) {
        let of: Vec<_> = rows.iter().filter(|r| r.0 == g).collect();
        if of.is_empty() {
            continue;
        }
        println!("{} {n}", q.sty.bold(g.title()));
        for (_, t, b) in of {
            let u = q.unmet(t);
            let note = match u.is_empty() {
                true => String::new(),
                false => format!("blocked by {}", ids_str(&u)),
            };
            q.row(t, &note, &o);
            match b {
                Some(b) => {
                    // The row shows the branch it names; a suggested one it does not.
                    let name = match &t.branch {
                        Some(_) => String::new(),
                        None => format!("{} · ", b.name),
                    };
                    println!("    {name}{}", b.facts(repo, now).join(" · "));
                }
                None if t.branch.is_some() => {
                    let review = match (t.state, &t.rework) {
                        (State::Review, _) => " · submitted",
                        (_, Some(_)) => " · sent back",
                        _ => "",
                    };
                    println!("    no such branch here{review}");
                }
                None => {}
            }
        }
    }
    if rows.len() < total {
        println!("… {} more (--limit)", total - rows.len());
    }
    if total == 0 && blocked.is_empty() {
        println!("(nothing open)");
    }
    if !blocked.is_empty() {
        println!("{} blocked: {}", blocked.len(), ids_str(&blocked));
    }
    Ok(())
}
