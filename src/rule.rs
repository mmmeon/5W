//! rule — landing by the owner's standing grant (`accept --by-rule`), and what
//! waits for the owner (`pending`). Design: docs/accept-by-rule.md.
//!
//! What a session can write is no evidence: not the review refs, not the queue,
//! not a flag. The grant is a file root owns at a fixed path; who submitted and
//! who reviewed is read from records only 5w writes, in a directory the grant
//! names outside every sandbox; the check is run here, on the merge, now.

use crate::bail;
use crate::config::{self, Val};
use crate::git;
use crate::queue::{self, State, Task};
use crate::review;
use crate::store::Repo;
use crate::util::{Res, parse_id, shell_path, shell_word, short};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const GRANTS: &str = "/etc/5w/grants";
const RULE: &str = "reviewed-and-checked";

pub const GRANT_USAGE: &str = "usage: 5w grant <repo>... --check '<command>' [--owner-path <path>]... [--records <dir>] [--session-env <name>]";

/// The owner's grant for one repository.
#[derive(Debug, PartialEq, Clone)]
struct Grant {
    name: String,
    path: PathBuf,
    check: String,
    owner_paths: Vec<String>,
    records: PathBuf,
    session_env: String,
}

unsafe extern "C" {
    fn geteuid() -> u32;
}

/// The grant file and who must own it. A test build alone reads another place:
/// in a release build no variable moves it.
fn place() -> (PathBuf, u32, bool) {
    #[cfg(debug_assertions)]
    if let Some(p) = std::env::var_os("FIVEW_TEST_GRANTS") {
        // SAFETY: takes nothing and cannot fail.
        return (p.into(), unsafe { geteuid() }, false);
    }
    (GRANTS.into(), 0, true)
}

/// Whether only `uid` decides what is at `p`: never a symlink, `uid`'s own, and
/// not writable by group or others.
fn held_by(p: &Path, uid: u32) -> Res<()> {
    let m = p
        .symlink_metadata()
        .map_err(|e| format!("{}: {e}", p.display()))?;
    let who = if uid == 0 { "root" } else { "you" };
    if m.file_type().is_symlink() || m.uid() != uid || m.mode() & 0o022 != 0 {
        bail!(
            "{} must belong to {who}, be no symlink, and be writable by no one else (inside a sandbox it can read as another's: run 5w as a bare call)",
            p.display()
        );
    }
    Ok(())
}

/// Every grant, or `None` when the owner has made none.
fn grants() -> Res<Option<Vec<Grant>>> {
    let (file, uid, whole) = place();
    if let Err(e) = file.symlink_metadata() {
        if e.kind() == std::io::ErrorKind::NotFound {
            return Ok(None);
        }
        bail!("{}: {e}", file.display());
    }
    held_by(&file, uid)?;
    if whole {
        for d in file.ancestors().skip(1) {
            held_by(d, uid)?;
        }
    }
    let text = crate::util::read_capped(&file, crate::util::SMALL_CAP)
        .map_err(|e| format!("{}: {e}", file.display()))?;
    parse(&text)
        .map(Some)
        .map_err(|e| format!("{}: {e}", file.display()))
}

fn parse(text: &str) -> Res<Vec<Grant>> {
    let (mut records, mut session_env) = (None, None);
    let mut out: Vec<Grant> = Vec::new();
    let mut rules: Vec<(String, String)> = Vec::new();
    for (key, val) in config::parse_toml(text)? {
        let one = |v: &Val| match v {
            Val::Str(s) if config::is_one_line(s) && !s.is_empty() => Ok(s.clone()),
            _ => Err(format!("{key} must be one line of text")),
        };
        match key.as_str() {
            "records" => records = Some(PathBuf::from(one(&val)?)),
            "session_env" => session_env = Some(one(&val)?),
            k => {
                let Some((name, field)) = k
                    .strip_prefix("repos.")
                    .and_then(|r| r.split_once('.'))
                    .filter(|(n, _)| {
                        !n.is_empty()
                            && n.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    })
                else {
                    bail!(
                        "unknown key {} (records, session_env, [repos.<name>])",
                        crate::util::shown(k, 80)
                    );
                };
                let at = match out.iter().position(|g| g.name == name) {
                    Some(i) => i,
                    None => {
                        out.push(Grant {
                            name: name.into(),
                            path: PathBuf::new(),
                            check: String::new(),
                            owner_paths: Vec::new(),
                            records: PathBuf::new(),
                            session_env: String::new(),
                        });
                        out.len() - 1
                    }
                };
                let g = &mut out[at];
                match field {
                    "path" => g.path = one(&val)?.into(),
                    "check" => g.check = one(&val)?,
                    "rule" => rules.push((name.into(), one(&val)?)),
                    "owner_paths" => {
                        let Val::Arr(v) = &val else {
                            bail!("{key} must be a list of paths");
                        };
                        g.owner_paths = v.iter().map(one).collect::<Res<_>>()?;
                        // One that can match nothing would protect nothing.
                        if let Some(p) = g.owner_paths.iter().find(|p| {
                            p.contains(['*', '?', '[', '\\'])
                                || p.trim_end_matches('/')
                                    .split('/')
                                    .any(|c| matches!(c, "" | "." | ".."))
                        }) {
                            bail!(
                                "{key}: {p} is not a plain path from the repository's root, as `ci` or `src/main.rs`"
                            );
                        }
                    }
                    _ => bail!("unknown key {key} (path, rule, check, owner_paths)"),
                }
            }
        }
    }
    let records = records
        .filter(|r| r.is_absolute())
        .ok_or("records must name an absolute directory")?;
    let session_env = session_env.ok_or("session_env is missing")?;
    for g in &mut out {
        let n = &g.name;
        if !g.path.is_absolute() {
            bail!("repos.{n}.path must be absolute");
        }
        if !g.check.starts_with('/') {
            bail!("repos.{n}.check must start with a program's absolute path");
        }
        if !rules.iter().any(|(r, v)| r == n && v == RULE) {
            bail!("repos.{n}.rule must be \"{RULE}\"");
        }
        g.records = records.clone();
        g.session_env = session_env.clone();
    }
    Ok(out)
}

/// The grants of `all` whose path leads to `repo` now.
fn of(all: Vec<Grant>, repo: &Repo) -> Res<Vec<Grant>> {
    let here = std::fs::canonicalize(&repo.primary).map_err(|e| e.to_string())?;
    Ok(all
        .into_iter()
        .filter(|g| std::fs::canonicalize(&g.path).is_ok_and(|p| p == here))
        .collect())
}

/// Whether the grant file names `repo`, whoever owns the file: what decides
/// whether a repository is touched by it at all. An error: it cannot be read.
fn named(repo: &Repo) -> Res<bool> {
    let file = place().0;
    match crate::util::read_capped(&file, crate::util::SMALL_CAP) {
        Ok(t) => Ok(!of(parse(&t)?, repo)?.is_empty()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => bail!("{}: {e}", file.display()),
    }
}

/// The grants whose path leads to `repo` now, held to what a grant rests on. Their paths
/// are not judged (`judged` is what a landing asks): what is recorded goes under each, so
/// that no session, making one look unsound or lead elsewhere for a while, has a submit
/// or a rejection missed where the landing looks.
fn covering(repo: &Repo) -> Res<Vec<Grant>> {
    if matches!(named(repo), Ok(false)) {
        return Ok(Vec::new());
    }
    let Some(all) = grants()? else {
        return Ok(Vec::new());
    };
    let here = &repo.primary;
    let found = of(all, repo)?;
    // Unhardened, the trunk's `.5w.toml` picks where 5w makes worktrees: a
    // session could have it write files of a branch over the records.
    if !found.is_empty() && git::hardened().is_none() {
        bail!(
            "a grant counts only with the repository allowlist; the owner lists {} in ~/.config/5w/repos (README: Setup)",
            here.display()
        );
    }
    Ok(found)
}

/// The grant for `repo`: the first covering it whose path no session could have led here
/// (`git::swappable`). A refusal where there are only others, as the owner may have
/// granted those to another repository.
fn judged(repo: &Repo) -> Res<Option<Grant>> {
    let found = covering(repo)?;
    if found.is_empty() {
        return Ok(None);
    }
    let here = std::fs::canonicalize(&repo.primary).map_err(|e| e.to_string())?;
    let mut refused = None;
    for g in found {
        let Some(why) = git::swappable(&g.path, &here)? else {
            return Ok(Some(g));
        };
        let why = format!("the grant repos.{} counts for nothing here: {why}", g.name);
        // Said of the one that names this repository itself, if any does.
        if refused.is_none() || g.path == here {
            refused = Some(why);
        }
    }
    refused.map_or(Ok(None), Err)
}

fn needed(repo: &Repo) -> Res<Grant> {
    judged(repo)?.ok_or_else(|| {
        let at = place().0;
        let here = shell_path(&repo.primary);
        match at.exists() {
            true => format!(
                "{} grants nothing for {here}; the owner adds the table `5w grant {here} --check '<command>'` prints",
                at.display()
            ),
            false => format!(
                "no grant from the owner ({}); the owner makes one, in a terminal of their own: `5w grant {here} --check '<command>' | sudo sh -c 'mkdir -p /etc/5w && cat > {GRANTS}'`",
                at.display()
            ),
        }
    })
}

impl Grant {
    /// This run's session, as the harness names it.
    fn session(&self) -> Option<String> {
        std::env::var(&self.session_env)
            .ok()
            .filter(|v| config::is_worker_value(v))
    }

    /// The directory of this repository's records, or `None` where nothing was
    /// recorded yet.
    fn held(&self) -> Res<Option<PathBuf>> {
        let d = self.records.join(&self.name);
        if d.symlink_metadata()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(None);
        }
        self.made(&self.name).map(Some)
    }

    /// `records/<sub>`, made where missing, and the user's alone.
    fn made(&self, sub: &str) -> Res<PathBuf> {
        // SAFETY: takes nothing and cannot fail.
        let uid = unsafe { geteuid() };
        let d = self.records.join(sub);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&d)
            .map_err(|e| format!("cannot make {}: {e}", d.display()))?;
        held_by(&self.records, uid)?;
        held_by(&d, uid)?;
        Ok(d)
    }

    /// Every record of `id`, oldest first. A line 5w did not write that way is
    /// a refusal: it may be a verdict cut short.
    fn read(&self, id: u64) -> Res<Vec<Record>> {
        let Some(d) = self.held()? else {
            return Ok(Vec::new());
        };
        let f = d.join(id.to_string());
        let text = match crate::util::read_nofollow(&f) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => bail!("{}: {e}", f.display()),
        };
        text.lines()
            .map(|l| {
                let w: Vec<&str> = l.split(' ').collect();
                let [what, at, session, _time] = w[..] else {
                    bail!("{} holds a line 5w did not write", f.display());
                };
                Ok(Record {
                    what: what.into(),
                    at: at.into(),
                    session: (session != "-").then(|| session.to_string()),
                })
            })
            .collect()
    }

    /// A commit among `new` that was submitted for, or rejected at, a task
    /// other than `id`, and that task. A stacked branch carries its parent's
    /// commits, and whether those are good is the parent's review to say.
    fn others_work(&self, id: u64, new: &[&str]) -> Res<Option<(u64, String)>> {
        let Some(d) = self.held()? else {
            return Ok(None);
        };
        for e in std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))? {
            let name = e.map_err(|e| e.to_string())?.file_name();
            let Some(other) = name.to_str().and_then(|n| n.parse::<u64>().ok()) else {
                continue;
            };
            if other != id
                && let Some(r) = self.read(other)?.into_iter().find(|r| {
                    matches!(r.what.as_str(), "submit" | "rejected") && new.contains(&r.at.as_str())
                })
            {
                return Ok(Some((other, r.at)));
            }
        }
        Ok(None)
    }

    /// Hold `id` for one run: a second waits for nothing and is refused.
    fn hold(&self, id: u64) -> Res<std::fs::File> {
        let f = self.made(&self.name)?.join(format!("{id}.lock"));
        crate::util::plain_file(&f)?;
        let h = crate::util::write_options()
            .create(true)
            .mode(0o600)
            .open(&f)
            .map_err(|e| format!("{}: {e}", f.display()))?;
        if h.try_lock().is_err() {
            bail!("another accept --by-rule {id} is running; wait for it");
        }
        Ok(h)
    }

    fn write(&self, id: u64, what: &str, at: &str) -> Res<()> {
        let f = self.made(&self.name)?.join(id.to_string());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let who = self.session().unwrap_or("-".into());
        let mut o = crate::util::write_options();
        crate::util::plain_file(&f)?;
        o.append(true)
            .create(true)
            .mode(0o600)
            .open(&f)
            .and_then(|mut h| h.write_all(format!("{what} {at} {who} {now}\n").as_bytes()))
            .map_err(|e| format!("cannot write {}: {e}", f.display()))
    }
}

/// One line of a task's records: what happened, a commit, and the session that
/// ran 5w. `submit`, `reviewed`, `rejected`, `using` (a landing begins) and
/// `unused` (it did not happen) name the branch's commit; `landed` the trunk's.
#[derive(Debug)]
struct Record {
    what: String,
    at: String,
    session: Option<String>,
}

fn note(repo: &Repo, id: u64, what: &str, at: &str) -> Res<()> {
    // Each is tried, whatever became of the one before.
    let done: Vec<Res<()>> = covering(repo)?
        .iter()
        .map(|g| g.write(id, what, at))
        .collect();
    done.into_iter().collect()
}

/// `id` was submitted at `at` by this session. Best effort: without the record
/// the rule refuses that commit, and nothing else changes.
pub fn submitted(repo: &Repo, id: u64, at: &str) {
    if let Err(e) = note(repo, id, "submit", at) {
        eprintln!("note: #{id}: no session recorded, so accept --by-rule will refuse it ({e})");
    }
}

/// `id` is sent back at `at`: that commit never lands by rule, whatever is
/// written to its review ref later. A refusal where the grant names `repo` and
/// the record fails; a grant file nobody can read stops no reject.
pub fn rejected(repo: &Repo, id: u64, at: &str) -> Res<()> {
    if let Err(e) = named(repo) {
        eprintln!("note: #{id}: the rejection is not recorded for accept --by-rule ({e})");
        return Ok(());
    }
    note(repo, id, "rejected", at)
        .map_err(|e| format!("#{id} is not sent back, since its rejection cannot be recorded: {e}"))
}

/// Whether a grant covers `repo` and holds no session for `id`'s submit at `at`.
pub fn unrecorded(repo: &Repo, id: u64, at: &str) -> bool {
    let missing = |g: &Grant| {
        g.session().is_some()
            && g.read(id).is_ok_and(|v| {
                !v.iter()
                    .any(|r| r.what == "submit" && r.at == at && r.session.is_some())
            })
    };
    covering(repo).is_ok_and(|v| v.iter().any(missing))
}

fn rows(repo: &Repo) -> Res<Vec<Task>> {
    let mut v = queue::parse(&repo.committed()?.unwrap_or_default());
    review::overlay(repo, &mut v);
    Ok(v)
}

/// What is under review for `id`: its row, branch and submitted commit, the
/// branch being exactly there.
fn in_review(repo: &Repo, id: u64) -> Res<(Task, String, String)> {
    let t = rows(repo)?
        .into_iter()
        .find(|t| t.id == id)
        .ok_or_else(|| format!("no open task #{id} on {}", repo.trunk))?;
    if t.state != State::Review {
        bail!("#{id} is not submitted");
    }
    let lane = t.lane.as_deref().unwrap_or(&repo.cfg.default_lane);
    if !repo.cfg.lane(lane).is_some_and(|l| {
        !matches!(
            l.kind,
            config::LaneKind::Decision | config::LaneKind::Manual
        )
    }) {
        bail!("#{id} is >{lane}: the owner's to accept");
    }
    let (Some(b), Some(sub)) = (t.branch.clone(), t.submitted.clone()) else {
        bail!("#{id} names no branch or no submitted commit");
    };
    let tip = git::rev(&repo.primary, &format!("refs/heads/{b}"))
        .ok_or_else(|| format!("#{id}'s branch {b} is gone"))?;
    if tip != sub {
        bail!(
            "{b} is at {}, not at the submitted {}; submit it again",
            short(&tip),
            short(&sub)
        );
    }
    Ok((t, b, tip))
}

/// `reviewed <id> --at <commit>`: this session read that commit and accepts it.
pub fn reviewed(repo: &Repo, args: &[String]) -> Res<()> {
    let usage = "usage: 5w reviewed <id> --at <commit>";
    let (id, at) = match args {
        [id, f, at] if f == "--at" => (parse_id(id)?, at),
        [f, at, id] if f == "--at" => (parse_id(id)?, at),
        _ => bail!("{usage}"),
    };
    let g = needed(repo)?;
    let (_, b, tip) = in_review(repo, id)?;
    match git::recorded(&repo.primary, at) {
        git::Recorded::Commit(c) if c == tip => {}
        _ => bail!(
            "{at} is not the submitted commit {} of {b}; name the commit you read",
            short(&tip)
        ),
    }
    let me = g
        .session()
        .ok_or_else(|| format!("no session to record: {} is not set", g.session_env))?;
    let all = g.read(id)?;
    if all
        .iter()
        .any(|r| r.what == "submit" && r.session.as_deref() == Some(&me))
    {
        bail!("this session submitted #{id}; another session reviews it");
    }
    if all.iter().any(|r| r.what == "rejected" && r.at == tip) {
        bail!(
            "#{id} was rejected at {}; a fix is a new commit",
            short(&tip)
        );
    }
    g.write(id, "reviewed", &tip)?;
    println!("  #{id} reviewed at {} — recorded", short(&tip));
    Ok(())
}

/// The recorded evidence for landing `id` by rule, or what is missing.
fn evidence(repo: &Repo, g: &Grant, id: u64) -> Res<(String, String)> {
    if repo.cfg.gate_trunk {
        bail!(
            "gate_trunk is on: a landing there needs an accept, so `{} accept {id}`",
            repo.cfg.cmd_tasks
        );
    }
    let (_, b, tip) = in_review(repo, id)?;
    let base = git::merge_base(&repo.primary, &repo.trunk, &tip)?;
    let names = git::diff_names(&repo.primary, &base, &tip)?;
    let owners = g
        .owner_paths
        .iter()
        .map(|p| p.trim_end_matches('/'))
        .chain([crate::store::CONFIG_FILE]);
    for o in owners {
        if let Some(n) = names.split('\0').find(|n| {
            n.strip_prefix(o)
                .is_some_and(|r| r.is_empty() || r.starts_with('/'))
        }) {
            bail!("#{id} changes {}: the owner's to accept", git::esc_text(n));
        }
    }
    let new = git::rev_list(&repo.primary, &format!("{base}..{tip}"))?;
    let new: Vec<&str> = new.lines().collect();
    if let Some((by, at)) = g.others_work(id, &new)? {
        bail!(
            "{b} holds {} of #{by}; land #{by} first, then rebase {b} onto {} and submit it again — or the owner accepts it",
            short(&at),
            repo.trunk
        );
    }
    let all = g.read(id)?;
    if all.iter().any(|r| r.what == "rejected" && r.at == tip) {
        bail!(
            "#{id} was rejected at {}; a fix is a new commit",
            short(&tip)
        );
    }
    // A review is good for one landing: the owner may have undone it since.
    if all
        .iter()
        .rfind(|r| r.at == tip && matches!(r.what.as_str(), "using" | "unused"))
        .is_some_and(|r| r.what == "using")
    {
        bail!(
            "{} was already landed by rule (or that run died): submit a new commit, or the owner accepts it",
            short(&tip)
        );
    }
    let submits: Vec<&Record> = all.iter().filter(|r| r.what == "submit").collect();
    if submits.iter().any(|r| r.session.is_none()) {
        bail!("#{id} was once submitted with no session on record: the owner's to accept");
    }
    if !submits.iter().any(|r| r.at == tip) {
        bail!(
            "no session on record for the submit at {}; its author runs `{} submit {id}` again",
            short(&tip),
            repo.cfg.cmd_tasks
        );
    }
    let read = all.iter().any(|r| {
        r.what == "reviewed"
            && r.at == tip
            && r.session.is_some()
            && !submits.iter().any(|s| s.session == r.session)
    });
    if !read {
        bail!(
            "no review of {} by a session that did not submit it; a reviewer runs `{} reviewed {id} --at {tip}`",
            short(&tip),
            repo.cfg.cmd_tasks
        );
    }
    Ok((b, tip))
}

/// The checked-out merge, removed whatever becomes of the check.
struct Checkout<'a> {
    repo: &'a Repo,
    dir: PathBuf,
}

impl Drop for Checkout<'_> {
    fn drop(&mut self) {
        if let Err(e) = git::worktree_remove(&self.repo.primary, &self.dir) {
            eprintln!("note: {} was left behind ({e})", self.dir.display());
        }
    }
}

/// Merge `tip` into the trunk as it is now and run the grant's check on it.
/// Returns the commit checked: the trunk plus the merged files, on no branch.
fn check(repo: &Repo, g: &Grant, id: u64, branch: &str, tip: &str) -> Res<String> {
    let p = &repo.primary;
    let trunk = &repo.trunk;
    let base =
        git::rev(p, &format!("refs/heads/{trunk}")).ok_or_else(|| format!("no branch {trunk}"))?;
    let m = git::merge_tree(p, &base, tip)?;
    if !m.ok {
        bail!("{branch} does not merge into {trunk} cleanly; rebase it, then submit again");
    }
    let tree = m.stdout.lines().next().unwrap_or_default().to_string();
    let merged = git::commit_tree_unsigned(p, &tree, &[&base], "5w: a merge under check")?;
    // Apart from the records. A run that was killed left its own here; `id` is
    // held, so whatever is there is no one's.
    let dir = g.made(".check")?.join(format!("{}-{id}", g.name));
    let _ = git::worktree_remove(p, &dir);
    if dir.symlink_metadata().is_ok() {
        std::fs::remove_dir_all(&dir)
            .map_err(|e| format!("{} is in the way ({e}); remove it", dir.display()))?;
    }
    git::worktree_add_detached(p, &dir, &merged)?;
    let tree = Checkout { repo, dir };
    if !git::whole_checkout(&tree.dir)? {
        bail!("the merge is not checked out whole, so a check would prove nothing; nothing landed");
    }
    let log = g.made(&g.name)?.join(format!("{id}.log"));
    crate::util::plain_file(&log)?;
    let out = crate::util::write_options()
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&log)
        .map_err(|e| format!("{}: {e}", log.display()))?;
    let err = out.try_clone().map_err(|e| e.to_string())?;
    let line = check_line(&g.check, &tree.dir);
    print!("rule: checking {branch} merged into {trunk}: {line}\n");
    let mut c = Command::new("/bin/sh");
    c.args(["-c", &line])
        .current_dir(&tree.dir)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    for (k, _) in std::env::vars_os() {
        let n = k.to_string_lossy();
        if n.starts_with("GIT_") || n.starts_with("FIVEW_") {
            c.env_remove(&k);
        }
    }
    let s = c.status().map_err(|e| format!("cannot run {line}: {e}"))?;
    if !s.success() {
        let how = s
            .code()
            .map_or("was killed".into(), |n| format!("exited {n}"));
        bail!("the check {how}; nothing landed — read {}", log.display());
    }
    if git::rev(&tree.dir, "HEAD").as_deref() != Some(merged.as_str())
        || !git::tracked_changes(&tree.dir)?.is_empty()
        || !git::whole_checkout(&tree.dir)?
    {
        bail!("files under check changed while it ran, so it proves nothing; nothing landed");
    }
    Ok(merged)
}

/// `accept --by-rule <id> [--dry-run]`.
pub fn accept(repo: &Repo, args: &[String]) -> Res<()> {
    let usage = "usage: 5w accept --by-rule <id> [--dry-run]";
    let (mut id, mut dry) = (None, false);
    for a in args {
        match a.as_str() {
            "--by-rule" => {}
            "--dry-run" => dry = true,
            a if a.starts_with('-') => {
                bail!("--by-rule takes no {a}: the rule reads the evidence itself ({usage})")
            }
            a if id.is_none() => id = Some(parse_id(a)?),
            _ => bail!("{usage}"),
        }
    }
    let id = id.ok_or(usage)?;
    if crate::store::batching() {
        bail!("accept --by-rule lands a branch: run it alone, not in a batch");
    }
    let g = needed(repo)?;
    let _held = match dry {
        true => None,
        false => Some(g.hold(id)?),
    };
    let (branch, tip) = evidence(repo, &g, id)?;
    crate::ship::by_rule(repo, &branch, None)?;
    if dry {
        println!("rule: #{id} has its evidence; the check on the merge was not run");
        return Ok(());
    }
    let checked = check(repo, &g, id, &branch, &tip)?;
    // The check took its time: everything is read again.
    let g = needed(repo)?;
    if evidence(repo, &g, id)? != (branch.clone(), tip.clone()) {
        bail!("#{id} changed during the check; run it again");
    }
    let p = &repo.primary;
    let trunk = format!("refs/heads/{}", repo.trunk);
    let before = git::rev(p, &trunk).ok_or("cannot read the trunk")?;
    g.write(id, "using", &tip)?;
    let shipped = crate::ship::by_rule(repo, &branch, Some(&checked));
    // Read back what the trunk holds, not what ship says it did: it can land
    // the branch and then fail to remove its worktree.
    let Some(landed) = landing(repo, id, &before, &checked)? else {
        // The review is given back only when nothing can have landed: ship
        // refused, and the trunk gained no code.
        if let Err(e) = shipped {
            let now = git::rev(p, &trunk).ok_or("cannot read the trunk")?;
            if same_code(repo, &before, &now)? {
                g.write(id, "unused", &tip)?;
            }
            return Err(e);
        }
        bail!(
            "{0} does not read back as #{id} landed by rule; look at `git log {1}`",
            repo.trunk,
            shell_word(&repo.trunk)
        );
    };
    g.write(id, "landed", &landed)?;
    // Not a revert: that conflicts once the queue has moved on.
    println!(
        "rule: #{id} landed by rule on the local {}, not pushed. To undo it, on {0}: git diff --no-ext-diff --no-textconv --binary --src-prefix=a/ --dst-prefix=b/ {before} {landed} -- . {} {} | git apply -R --index && git commit -m 'revert: #{id}' && {} reopen {id}",
        repo.trunk,
        shell_word(&format!(":!{}", repo.cfg.file)),
        shell_word(&format!(":!{}", repo.cfg.archive)),
        repo.cfg.cmd_tasks
    );
    shipped
}

/// The first commit after `before` on the trunk that closes `id` by rule and
/// holds the checked files.
fn landing(repo: &Repo, id: u64, before: &str, checked: &str) -> Res<Option<String>> {
    let p = &repo.primary;
    let new = git::rev_list_reverse(p, &format!("{before}..refs/heads/{}", repo.trunk))?;
    for c in new.lines() {
        let closed = queue::parse(&git::show_file(p, c, &repo.cfg.file).unwrap_or_default())
            .iter()
            .any(|t| t.id == id && t.state == State::Done && t.by.as_deref() == Some("rule"));
        if closed && same_code(repo, checked, c)? {
            return Ok(Some(c.to_string()));
        }
    }
    Ok(None)
}

/// Whether `a` and `b` hold the same files, the queue's aside.
pub fn same_code(repo: &Repo, a: &str, b: &str) -> Res<bool> {
    Ok(git::diff_names(&repo.primary, a, b)?
        .split('\0')
        .filter(|n| !n.is_empty())
        .all(|n| n == repo.cfg.file || n == repo.cfg.archive))
}

/// The trailer a landing by rule carries.
pub fn trailer() -> String {
    format!("Landed-by: rule {RULE}")
}

// --- grant ------------------------------------------------------------------------------

/// The grant's check with `{dir}` filled in, for `/bin/sh -c`: in plain single
/// quotes where it is not bare, never the `$'...'` a paste gets, which dash
/// does not read. A newline or an ESC in it is passed as it is.
fn check_line(check: &str, dir: &Path) -> String {
    let dir = dir.to_string_lossy();
    let word = match shell_word(&dir) {
        w if w == dir => w,
        _ => format!("'{}'", dir.replace('\'', r"'\''")),
    };
    check.replace("{dir}", &word)
}

fn toml_text(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '\\' | '"' => o.extend(['\\', c]),
            c if crate::out::hidden(c) => o += &format!("\\U{:08x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}

/// Print the grant for the owner to install. 5w never writes it: that takes
/// root, and root should not run a binary the owner's sessions could replace.
pub fn grant(args: &[String]) -> Res<()> {
    let (mut repos, mut owner) = (Vec::new(), Vec::new());
    let (mut check, mut records) = (None, None);
    let mut env = "CLAUDE_CODE_SESSION_ID".to_string();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(GRANT_USAGE);
        match a.as_str() {
            "-h" | "--help" => {
                println!("{GRANT_USAGE}");
                return Ok(());
            }
            "--check" => check = Some(value()?),
            "--owner-path" => owner.push(value()?),
            "--records" => records = Some(value()?),
            "--session-env" => env = value()?,
            a if a.starts_with('-') => bail!("unknown flag {a} for grant ({GRANT_USAGE})"),
            a => repos.push(
                std::fs::canonicalize(a)
                    .map_err(|e| format!("{a}: {e}"))?
                    .to_string_lossy()
                    .into_owned(),
            ),
        }
    }
    let check = check.ok_or(GRANT_USAGE)?;
    if repos.is_empty() {
        bail!("{GRANT_USAGE}");
    }
    let records = match (records, std::env::var("HOME")) {
        (Some(r), _) => r,
        (None, Ok(h)) => format!("{h}/.local/state/5w"),
        (None, Err(_)) => bail!("HOME is not set; name the records directory with --records"),
    };
    let mut out = format!(
        "# {GRANTS}: root's file. Remove it to withdraw every grant.\n# check: runs a branch's own code, so it must jail it: unjailed, that code can write the records.\n# records: a directory no session's sandbox may write.\nrecords = {}\nsession_env = {}\n",
        toml_text(&records),
        toml_text(&env)
    );
    let mut names: Vec<String> = Vec::new();
    for r in &repos {
        let base: String = Path::new(r)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let name = match names.contains(&base) {
            true => format!("{base}-{}", names.len() + 1),
            false => base,
        };
        let paths: Vec<String> = owner.iter().map(|p| toml_text(p)).collect();
        out += &format!(
            "\n[repos.{name}]\npath = {}\nrule = \"{RULE}\"\ncheck = {}\nowner_paths = [{}]\n",
            toml_text(r),
            toml_text(&check),
            paths.join(", ")
        );
        names.push(name);
    }
    parse(&out)?;
    print!("{out}");
    Ok(())
}

// --- pending ----------------------------------------------------------------------------

/// `pending`: what waits for the owner in every repository the allowlist
/// names, else in this one. Each is read by a 5w started in it, which admits
/// it and reads its config as any run there would.
pub fn pending(args: &[String]) -> Res<()> {
    if let Some(a) = args.first() {
        bail!("pending takes no {a} (5w pending --help)");
    }
    let (roots, unknown) = match git::allowed_roots()? {
        Some(r) => r,
        None => {
            let here = std::env::current_dir().map_err(|e| e.to_string())?;
            (vec![here], Vec::new())
        }
    };
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut any = !unknown.is_empty();
    for line in unknown {
        println!("not read: {line}");
    }
    for r in roots {
        let o = Command::new(&me)
            .args(["pending", "--here"])
            .current_dir(&r)
            .stdin(Stdio::null())
            .output();
        match o {
            Ok(o) if o.status.success() => {
                let text = String::from_utf8_lossy(&o.stdout);
                any |= !text.trim().is_empty();
                print!("{text}");
            }
            Ok(o) => println!(
                "{}: not read ({})",
                git::esc_path(&r),
                crate::util::one_line(&String::from_utf8_lossy(&o.stderr))
            ),
            Err(e) => println!("{}: not read ({e})", git::esc_path(&r)),
        }
    }
    if !any {
        println!("nothing waits for the owner");
    }
    Ok(())
}

/// One repository's part of `pending`, nothing where nothing waits.
pub fn pending_here(repo: &Repo) -> Res<()> {
    let p = &repo.primary;
    let mut tasks = rows(repo)?;
    tasks.extend(queue::parse(&repo.committed_archive()?));
    let done: Vec<u64> = tasks
        .iter()
        .filter(|t| t.state == State::Done)
        .map(|t| t.id)
        .collect();
    let g = judged(repo);
    let title = |t: &Task| crate::util::shown(&t.text, 80);
    let mut lines = Vec::new();
    for t in &tasks {
        let kind = repo
            .cfg
            .lane(t.lane.as_deref().unwrap_or(&repo.cfg.default_lane))
            .map(|l| l.kind);
        let b = t.branch.as_deref().unwrap_or("-");
        match t.state {
            State::Review => {
                let rule = match &g {
                    Ok(None) => String::new(),
                    Ok(Some(g)) => match evidence(repo, g, t.id) {
                        Ok(_) => format!(" — by rule: `5w accept --by-rule {}`", t.id),
                        Err(e) => format!(" — not by rule: {e}"),
                    },
                    Err(e) => format!(" — not by rule: {e}"),
                };
                lines.push(format!("  #{} accept [{b}] {}{rule}", t.id, title(t)));
            }
            State::Done
                if t.via.as_deref() == Some("review")
                    && b != repo.trunk
                    && git::branch_exists(p, b) =>
            {
                lines.push(format!("  #{} ship [{b}] {}", t.id, title(t)))
            }
            State::Open
                if matches!(
                    kind,
                    Some(config::LaneKind::Decision | config::LaneKind::Manual)
                ) && t.needs.iter().all(|n| done.contains(n)) =>
            {
                let what = match kind {
                    Some(config::LaneKind::Decision) => "decide",
                    _ => "do by hand",
                };
                lines.push(format!("  #{} {what} {}", t.id, title(t)))
            }
            _ => {}
        }
    }
    if !lines.is_empty() {
        println!("{} ({} waiting)", git::esc_path(p), lines.len());
        lines.iter().for_each(|l| println!("{l}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "records = \"/r\"\nsession_env = \"S\"\n[repos.a]\npath = \"/a\"\nrule = \"reviewed-and-checked\"\ncheck = \"/bin/true\"\n";

    #[test]
    fn a_grant_names_everything_it_rests_on() {
        assert_eq!(parse(OK).unwrap().len(), 1);
        for (from, to) in [
            ("records = \"/r\"\n", ""),
            ("\"/r\"", "\"r\""),
            ("session_env = \"S\"\n", ""),
            ("path = \"/a\"\n", ""),
            ("rule = \"reviewed-and-checked\"\n", ""),
            ("\"reviewed-and-checked\"", "\"anything\""),
            ("\"/bin/true\"", "\"true\""),
            ("check =", "chekc ="),
            ("check =", "owner_paths = [\"./ci\"]\ncheck ="),
            ("check =", "owner_paths = [\"/ci\"]\ncheck ="),
            ("check =", "owner_paths = [\"ci/*\"]\ncheck ="),
            ("check =", "owner_paths = [\"a/../ci\"]\ncheck ="),
        ] {
            let bad = OK.replace(from, to);
            assert_ne!(bad, OK);
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_check_gets_its_directory_as_a_word_any_sh_reads() {
        let line = |d: &str| check_line("make -C {dir}", Path::new(d));
        assert_eq!(line("/a/b"), "make -C /a/b");
        assert_eq!(line("/a b/it's"), r"make -C '/a b/it'\''s'");
        assert_eq!(line("/a\n\x1b\u{202e}$x"), "make -C '/a\n\x1b\u{202e}$x'");
    }

    #[test]
    fn a_grants_text_reads_back_as_given_and_prints_as_written() {
        let odd = "/a\"\\\n\x1b[2K\u{9b}\u{202e}\u{e0041}\u{e9}";
        let text = toml_text(odd);
        assert_eq!(crate::out::line(&text), text);
        assert!(text.contains("\\U0000001b[2K"), "{text}");
        let read = config::parse_toml(&format!("k = {text}\n")).unwrap();
        assert!(matches!(&read[0].1, Val::Str(s) if s == odd), "{text}");
    }

    #[test]
    fn a_file_the_user_owns_is_not_roots() {
        // SAFETY: takes nothing and cannot fail.
        if unsafe { geteuid() } == 0 {
            return;
        }
        let f = std::env::temp_dir().join(format!("5w-grant-{}", std::process::id()));
        std::fs::write(&f, OK).unwrap();
        assert!(held_by(&f, 0).unwrap_err().contains("must belong to root"));
        std::fs::remove_file(&f).unwrap();
    }
}
