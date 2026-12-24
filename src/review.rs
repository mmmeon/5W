//! review — a task's review state, on a ref instead of in a queue commit.
//!
//! The trunk records a row's birth and its death; what happens in between —
//! submitted, sent back, submitted again — lives on `refs/5w/review/<id>`, a
//! commit per event chained onto the one before it. The queue file keeps its
//! `[ ]` mark the whole time, so a round of review costs the trunk nothing, and
//! `submitted:`/`reviewed:`/`via:` still land in the file when the row closes:
//! an archived row reads exactly as it did when `[~]` was committed.
//!
//! The ref is the whole record, so it has to travel: a review whose ref never
//! reaches the remote is visible only on the machine that wrote it. 5W never
//! pushes, so `submit` and `reject` name the push, and `doctor` names a remote
//! whose refspecs leave the namespace behind.
//!
//! A submit's commit carries the submitted tip's tree and takes the tip as a
//! parent — the second, where it chains onto an earlier event, and the only one
//! where it opens the chain — so pushing the ref pushes the work it is about,
//! and `git diff <trunk> refs/5w/review/<id>` is the change under review.
//!
//! **A review ends.** Whatever settles the row — accept, ship's close, a close
//! without review, or a reopen taking a closed row back — moves the chain to
//! `refs/5w/log/<id>` and drops the live ref, because from there the row is the
//! record. Without that the last submit would be overlaid back over a reopened
//! row, and `refs/5w/review/` would grow with every task the repository ever
//! had. The log keeps the history `audit` measures, one chain per task: a new
//! review opens on the log's tip, so the rounds are one line of events.

use crate::git;
use crate::queue::{State, Task};
use crate::store::Repo;
use crate::util::Res;
use std::collections::{HashMap, HashSet};

/// What a review event is. A review in flight is a `Submit`; a `Reject` sends it
/// back. The verdict that ends it is the accept, and that is a queue commit on
/// the trunk — the row's death belongs in the file, so the ref never records it
/// and the two can never disagree about whether a task is closed.
///
/// A `Land` is not a verdict either: it is the commit a squashed landing closed
/// the row as reviewed at, when ship rebased the submitted one first (#162).
/// The squash leaves that commit off the trunk, so the log is what carries it
/// to a server or CI that checks the close (`lint::is_landing`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Submit,
    Reject,
    Land,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Submit => "submit",
            Kind::Reject => "reject",
            Kind::Land => "land",
        }
    }

    fn parse(s: &str) -> Option<Kind> {
        match s {
            "submit" => Some(Kind::Submit),
            "reject" => Some(Kind::Reject),
            "land" => Some(Kind::Land),
            _ => None,
        }
    }

    /// The state a row is in once this event is the last one: a `Land` is
    /// written as its row closes, so only a close that never committed leaves
    /// it last, and the submit it rebased still stands.
    pub fn state(self) -> State {
        match self {
            Kind::Submit | Kind::Land => State::Review,
            Kind::Reject => State::Open,
        }
    }
}

/// The most params one submit carries.
pub const MAX_PARAMS: usize = 8;

/// Who did the submitted work, as the submit's caller says: a claim nothing
/// checks, each part absent when not given. 5W gives no param key a meaning.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worker {
    pub agent: Option<String>,
    pub model: Option<String>,
    pub params: Vec<(String, String)>,
}

impl Worker {
    /// Set `key` in place, or add it after the others.
    fn set_param(&mut self, key: &str, value: &str) {
        match self.params.iter_mut().find(|(k, _)| k == key) {
            Some(p) => p.1 = value.to_string(),
            None => self.params.push((key.to_string(), value.to_string())),
        }
    }

    /// `self`, with what `newer` names put over it.
    pub fn corrected(&self, newer: &Worker) -> Worker {
        let mut out = self.clone();
        out.agent = newer.agent.clone().or(out.agent);
        out.model = newer.model.clone().or(out.model);
        for (k, v) in &newer.params {
            out.set_param(k, v);
        }
        out
    }

    /// The parts known, as text output shows them.
    pub fn facts(&self) -> Vec<String> {
        let named = |n: &str, v: &Option<String>| v.as_ref().map(|v| format!("{n}:{v}"));
        named("agent", &self.agent)
            .into_iter()
            .chain(named("model", &self.model))
            .chain(self.params.iter().map(|(k, v)| format!("{k}={v}")))
            .collect()
    }
}

/// One event on a task's review ref.
#[derive(Clone, Debug)]
pub struct Event {
    pub kind: Kind,
    pub id: u64,
    pub branch: Option<String>,
    /// The commit submitted, or the commit reviewed.
    pub at: Option<String>,
    /// Who did the work: a submit's alone.
    pub worker: Worker,
    /// Why it was sent back.
    pub rework: Option<String>,
    /// Committer time, seconds since the epoch.
    pub time: i64,
    /// The event commit itself; of a ref's last event, the ref's tip, a note
    /// put on top of it included: what the next write is a child of.
    pub commit: String,
}

pub fn ref_name(id: u64) -> String {
    format!("refs/5w/review/{id}")
}

/// Where a task's finished reviews live: the same chain, under a name no read of
/// the live queue scans.
pub fn log_ref_name(id: u64) -> String {
    format!("refs/5w/log/{id}")
}

/// The message an event commits. Read back by `parse`, so the two stay one
/// format: a subject a person reads, then a field per line.
fn message(repo: &Repo, e: &Event) -> String {
    let mut m = match e.kind {
        Kind::Submit => format!("{}: submit #{} for review", repo.cfg.commit_prefix, e.id),
        Kind::Reject => format!("{}: reject #{}", repo.cfg.commit_prefix, e.id),
        Kind::Land => format!(
            "{}: land #{} rebased, squashed",
            repo.cfg.commit_prefix, e.id
        ),
    };
    m += &format!("\n\nReview: {}\nTask: {}", e.kind.name(), e.id);
    if let Some(b) = &e.branch {
        m += &format!("\nBranch: {b}");
    }
    if let Some(a) = &e.at {
        m += &format!("\nAt: {a}");
    }
    if let Some(a) = &e.worker.agent {
        m += &format!("\nAgent: {a}");
    }
    if let Some(v) = &e.worker.model {
        m += &format!("\nModel: {v}");
    }
    for (k, v) in &e.worker.params {
        m += &format!("\nParam: {k}={v}");
    }
    // Last, and read to the end: a reason may run to several lines.
    if let Some(r) = &e.rework {
        m += &format!("\nRework: {r}");
    }
    m
}

/// An event from a commit's message; `None` for a commit that is not one, so a
/// ref someone else wrote under the namespace is ignored rather than trusted —
/// one whose `Branch` is not a branch name or whose `At` is not hex included,
/// since both reach git. A bad `Agent`, `Model` or `Param` reaches nothing, so
/// it alone is dropped and the event stands.
fn parse(commit: &str, time: i64, text: &str) -> Option<Event> {
    let mut kind = None;
    let (mut id, mut branch, mut at, mut rework) = (None, None, None, None);
    let mut worker = Worker::default();
    let good = |v: &str| crate::config::is_worker_value(v);
    let mut lines = text.lines();
    while let Some(l) = lines.next() {
        match l.split_once(": ") {
            Some(("Review", v)) => kind = Kind::parse(v.trim()),
            Some(("Task", v)) => id = v.trim().parse::<u64>().ok(),
            Some(("Branch", v)) => branch = Some(v.trim().to_string()),
            Some(("At", v)) => at = Some(v.trim().to_string()),
            Some(("Agent", v)) if good(v.trim()) => worker.agent = Some(v.trim().to_string()),
            Some(("Model", v)) if good(v.trim()) => worker.model = Some(v.trim().to_string()),
            Some(("Param", v)) => {
                if let Some((k, v)) = v.trim().split_once('=')
                    && crate::config::is_param_key(k)
                    && good(v)
                    && (worker.params.len() < MAX_PARAMS || worker.params.iter().any(|p| p.0 == k))
                {
                    worker.set_param(k, v);
                }
            }
            Some(("Rework", v)) => {
                let rest: Vec<&str> = std::iter::once(v).chain(lines).collect();
                rework = Some(rest.join("\n").trim().to_string());
                break;
            }
            _ => {}
        }
    }
    let hex = |v: &String| !v.is_empty() && v.bytes().all(|b| b.is_ascii_hexdigit());
    if branch
        .as_deref()
        .is_some_and(|b| !crate::config::is_branch_name(b))
        || at.as_ref().is_some_and(|a| !hex(a))
    {
        return None;
    }
    let kind = kind?;
    if kind != Kind::Submit {
        worker = Worker::default();
    }
    Some(Event {
        kind,
        id: id?,
        branch,
        at,
        worker,
        rework,
        time,
        commit: commit.to_string(),
    })
}

/// The last event on every review ref, by task id. One git call: the overlay
/// every read of the live queue puts over the file. A ref whose tip is no event
/// (a note somebody committed on it) costs a walk of its own.
pub fn latest(repo: &Repo) -> HashMap<u64, Event> {
    tips(repo).0
}

/// Live review refs that hold no event of their task at all: `doctor`'s line.
pub fn silent(repo: &Repo) -> Vec<u64> {
    let mut out = tips(repo).1;
    out.sort_unstable();
    out
}

fn tips(repo: &Repo) -> (HashMap<u64, Event>, Vec<u64>) {
    let (mut out, mut silent) = (HashMap::new(), Vec::new());
    let Ok(text) = git::review_refs(&repo.primary) else {
        return (out, silent);
    };
    for rec in text.split('\x01') {
        let rec = rec.trim_start_matches('\n');
        let mut f = rec.splitn(4, '\0');
        let (Some(name), Some(sha), Some(time), Some(body)) =
            (f.next(), f.next(), f.next(), f.next())
        else {
            continue;
        };
        // `01` is not the ref 5w writes for #1.
        let Some(id) = name
            .strip_prefix("refs/5w/review/")
            .and_then(|t| t.parse::<u64>().ok())
            .filter(|id| ref_name(*id) == name)
        else {
            continue;
        };
        let time = time.parse::<i64>().ok();
        // The ref's name and the commit's own record of the id must agree, or
        // the commit says nothing about either task.
        let event = time
            .and_then(|t| parse(sha, t, body))
            .filter(|e| e.id == id);
        match event.or_else(|| last(repo, id)) {
            Some(e) => {
                out.insert(id, e);
            }
            None => silent.push(id),
        }
    }
    (out, silent)
}

/// A commit on a review ref as `git::review_log` prints it: sha, parents, time
/// and message.
type Logged<'a> = (&'a str, &'a str, &'a str, &'a str);

fn logged(rec: &str) -> Option<Logged<'_>> {
    let mut f = rec.trim_start_matches('\n').splitn(4, '\0');
    Some((f.next()?, f.next()?, f.next()?, f.next()?))
}

/// The commit a chain ended at for want of a parent, and the `At:` of the event it
/// holds, if it holds one.
struct Root {
    commit: String,
    at: Option<String>,
}

/// The events of task `id` on the chain whose last commit is `tip`, newest first,
/// the commit the walk would have read next (`None` where the chain ended), and the
/// one it ended at if that has no parent, as in a shallow clone's oldest commits.
/// `commits` is the first-parent line from `tip` down; one that is no event, a
/// note, is passed over. The chain ends at the event that opened the review,
/// whose one parent is the commit it submits (`record`; every later event has
/// the one before it first): below lies the work, whose messages are the
/// worker's and no events. After a history rewrite that parent is not what `At:`
/// says, so a submit or land with one parent ends it too, unless that parent is
/// an event of the task. A note there, or an event `commits` leaves out, reads as
/// the work would: 5w writes neither below a submit with one parent.
fn walk<'a>(
    tip: &'a str,
    commits: impl Iterator<Item = Logged<'a>>,
    id: u64,
) -> (Vec<Event>, Option<&'a str>, Option<Root>) {
    let mut out: Vec<Event> = Vec::new();
    let mut root = None;
    let mut next = Some(tip);
    let mut lone = false;
    for (sha, parents, time, body) in commits {
        let event = time
            .parse::<i64>()
            .ok()
            .and_then(|t| parse(sha, t, body))
            .filter(|e| e.id == id);
        if lone && event.is_none() {
            break;
        }
        next = parents.split(' ').next().filter(|p| !p.is_empty());
        root = next.is_none().then(|| Root {
            commit: sha.to_string(),
            at: event.as_ref().and_then(|e| e.at.clone()),
        });
        let Some(mut e) = event else {
            continue;
        };
        if out.is_empty() {
            e.commit = tip.to_string();
        }
        let single = next.is_some() && !parents.contains(' ');
        let opens = single
            && e.at
                .as_ref()
                .is_some_and(|at| parents.starts_with(&at.to_lowercase()));
        lone = single && matches!(e.kind, Kind::Submit | Kind::Land);
        out.push(e);
        if opens {
            return (out, None, None);
        }
    }
    (out, next.filter(|_| !lone), root)
}

/// The events of `id` on the ref `name`, whose tip is `tip`, newest first.
/// `done` is the tip of the task's log where the rounds it holds are left out.
///
/// The trunk is excluded to save reading the work under the chain, and for
/// nothing else: a landing that kept another task's review ref as a parent puts
/// events on the trunk, and a chain cut short there is read again whole (#231).
fn chain(repo: &Repo, name: &str, tip: &str, id: u64, done: Option<&str>) -> Res<Vec<Event>> {
    let p = &repo.primary;
    let trunk = format!("refs/heads/{}", repo.trunk);
    // A clone may hold the trunk only as `origin/<trunk>`.
    let trunk = git::rev(p, &trunk).map(|_| trunk);
    // `git::review_log` is oldest first.
    let read = |not: &[&str]| {
        let text = git::review_log(p, name, not)?;
        let (events, next, _) = walk(tip, text.split('\x01').rev().filter_map(logged), id);
        Ok::<_, String>((events, next.is_some_and(|n| Some(n) != done)))
    };
    let not: Vec<&str> = trunk.as_deref().into_iter().chain(done).collect();
    let (events, cut) = read(&not)?;
    if !cut || trunk.is_none() {
        return Ok(events);
    }
    read(&not[1..]).map(|(events, _)| events)
}

/// Every event on one task's ref, oldest first: the task's review history, and
/// what `audit` measures instead of the trunk's queue commits.
pub fn log(repo: &Repo, id: u64) -> Vec<Event> {
    let name = ref_name(id);
    let Some(tip) = git::rev(&repo.primary, &name) else {
        return Vec::new();
    };
    let done = git::rev(&repo.primary, &log_ref_name(id));
    let mut out = chain(repo, &name, &tip, id, done.as_deref()).unwrap_or_default();
    out.reverse();
    out
}

/// Every commit `id` was submitted at, from its live review and its finished
/// ones; `None` when this clone holds neither ref. What `lint`
/// holds a close folded into a landing to: the commit a row says was reviewed
/// has to be one somebody submitted for it (#136).
pub fn submits(repo: &Repo, id: u64) -> Option<Vec<String>> {
    let p = &repo.primary;
    let names: Vec<(String, String)> = [ref_name(id), log_ref_name(id)]
        .into_iter()
        .filter_map(|n| git::rev(p, &n).map(|tip| (n, tip)))
        .collect();
    if names.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for (name, tip) in &names {
        for e in chain(repo, name, tip, id, None).unwrap_or_default() {
            if let (Kind::Submit, Some(at)) = (e.kind, e.at)
                && !out.contains(&at)
            {
                out.push(at);
            }
        }
    }
    Some(out)
}

/// The last event on one task's ref.
pub fn last(repo: &Repo, id: u64) -> Option<Event> {
    log(repo, id).pop()
}

/// The state the refs put over what the file says. A closed row is closed —
/// the file is the death certificate — and anything else takes its state,
/// `submitted:`, `branch:` and `rework:` from its last review event — but for
/// the branch of a rejected row that names one, which is the row's own. Returns
/// the events it read, for what a row has no field for.
pub fn overlay(repo: &Repo, tasks: &mut [Task]) -> HashMap<u64, Event> {
    if tasks.iter().all(|t| t.state == State::Done) {
        return HashMap::new();
    }
    let events = latest(repo);
    apply(&events, tasks);
    events
}

/// `overlay` against events already read: for a caller holding several parses
/// of the same queue, one git call for all of them.
pub fn apply(events: &HashMap<u64, Event>, tasks: &mut [Task]) {
    for t in tasks.iter_mut().filter(|t| t.state != State::Done) {
        let Some(e) = events.get(&t.id) else { continue };
        t.state = e.kind.state();
        match e.kind {
            Kind::Submit => {
                t.submitted = e.at.clone();
                t.rework = None;
            }
            Kind::Reject => {
                t.submitted = None;
                t.rework = e.rework.clone();
            }
            Kind::Land => {}
        }
        // Sent back, a task may move to another branch: `set <id> branch` is
        // newer than the event, which only fills in for a row naming none.
        let moved = e.kind == Kind::Reject && t.branch.is_some();
        if !moved && let Some(b) = &e.branch {
            t.branch = Some(b.clone());
        }
    }
}

/// Write `e` onto `refs/5w/review/<id>`, chained onto the event before it.
/// `prev` is what the ref held when the caller read it: a ref that has moved
/// since is a second review in flight, and the write is refused rather than
/// lost.
pub fn record(repo: &Repo, e: &Event, prev: Option<&Event>) -> Res<String> {
    let p = &repo.primary;
    let name = ref_name(e.id);
    let old = prev.map(|p| p.commit.clone()).unwrap_or_default();
    let mut parents: Vec<String> = Vec::new();
    match prev {
        Some(p) => parents.push(p.commit.clone()),
        // A new review opens on what the task's finished ones left, so its log
        // is one chain and every close of it is a fast-forward.
        None => parents.extend(git::rev(p, &log_ref_name(e.id))),
    }
    // A submit takes the commit it submits as a parent, so the ref carries the
    // work: one push of the ref and the reviewer has both. A land, the commit
    // it closed at, for the same reason.
    let tree = match (&e.at, e.kind) {
        (Some(at), Kind::Submit | Kind::Land) => {
            if !parents.iter().any(|x| x == at) {
                parents.push(at.clone());
            }
            git::tree_of(p, at)?
        }
        _ => match prev {
            Some(prev) => git::tree_of(p, &prev.commit)?,
            None => git::empty_tree(p)?,
        },
    };
    if parents.is_empty() {
        // Nothing to chain onto and nothing submitted: an empty root commit.
        let sha = git::commit_tree_parents(p, &tree, &[], &message(repo, e), &[])?;
        git::update_ref(p, &name, &sha, &old, &reason(e))?;
        return Ok(sha);
    }
    let refs: Vec<&str> = parents.iter().map(|s| s.as_str()).collect();
    let sha = git::commit_tree_parents(p, &tree, &refs, &message(repo, e), &[])?;
    git::update_ref(p, &name, &sha, &old, &reason(e)).map_err(|err| {
        format!(
            "#{}: {name} moved while it was being written ({err}) — read it again",
            e.id
        )
    })?;
    Ok(sha)
}

/// Put `at` — the rebased commit a squashed landing closed `id` as reviewed at —
/// on `id`'s review, unless the review already carries it: the squash leaves it
/// off the trunk, and a check of the close needs it (#162). Written before the
/// review ends, so the log the close names holds it.
pub fn carry(repo: &Repo, id: u64, at: &str) -> Res<()> {
    let p = &repo.primary;
    if [ref_name(id), log_ref_name(id)]
        .iter()
        .any(|r| git::rev(p, r).is_some() && git::is_ancestor(p, at, r))
    {
        return Ok(());
    }
    let prev = last(repo, id);
    record(
        repo,
        &Event {
            kind: Kind::Land,
            id,
            branch: prev.as_ref().and_then(|e| e.branch.clone()),
            at: Some(at.to_string()),
            worker: Worker::default(),
            rework: None,
            time: 0,
            commit: String::new(),
        },
        prev.as_ref(),
    )
    .map(|_| ())
}

/// End the review of `id`: its chain becomes the task's log and the live ref is
/// dropped, so nothing overlays a row the queue has settled. Inside a batch the
/// move waits for the commit, since a refusal on a later line takes the close
/// back and the review is still in flight.
pub fn close(repo: &Repo, id: u64) -> Res<()> {
    if crate::store::batching() {
        PENDING.with(|p| p.borrow_mut().push(id));
        return Ok(());
    }
    end(repo, id)
}

fn end(repo: &Repo, id: u64) -> Res<()> {
    let p = &repo.primary;
    let (name, done) = (ref_name(id), log_ref_name(id));
    let Some(live) = git::rev(p, &name) else {
        return Ok(());
    };
    let old = git::rev(p, &done).unwrap_or_default();
    git::update_ref(p, &done, &live, &old, &format!("5w: #{id}'s review ended"))?;
    git::delete_ref(p, &name, &live)
}

thread_local! {
    /// Closes a batch has made and not yet committed.
    static PENDING: std::cell::RefCell<Vec<u64>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// End every review a committed batch closed. A move that fails leaves a live
/// ref over a closed row, which `doctor` reports and a second close ends.
pub fn flush(repo: &Repo) {
    for id in PENDING.with(|p| std::mem::take(&mut *p.borrow_mut())) {
        if let Err(e) = end(repo, id) {
            eprintln!("warning: #{id} is closed, but its review ref did not end ({e})");
        }
    }
}

/// Forget them: the batch committed nothing, so nothing closed.
pub fn discard() {
    PENDING.with(|p| p.borrow_mut().clear());
}

fn reason(e: &Event) -> String {
    format!("5w {} #{}", e.kind.name(), e.id)
}

/// `git push` and `remote`, to paste: past a `--` where the name would read as
/// an option.
pub fn push_command(remote: &str) -> String {
    let end = if remote.starts_with('-') { "-- " } else { "" };
    format!("git push {end}{}", crate::util::shell_word(remote))
}

/// What to say once an event is on its ref: the ref is the record, and a record
/// only this clone holds is no record at all.
pub fn push_hint(repo: &Repo, id: u64) -> Option<String> {
    let remote = git::push_remote(&repo.primary, &repo.trunk)?;
    Some(format!(
        "  push the review so it is not this clone's alone: {} {}",
        push_command(&remote),
        ref_name(id)
    ))
}

/// Remotes whose fetch refspecs leave the review refs behind: a clone that does
/// not fetch them sees every task as open. `doctor` says so, with the fix.
pub fn unfetched_remotes(repo: &Repo) -> Vec<String> {
    let p = &repo.primary;
    let Some(remotes) = git::remotes(p) else {
        return Vec::new();
    };
    remotes
        .lines()
        .filter(|r| !r.is_empty())
        .filter(|r| {
            let fetch = git::config_all(p, &format!("remote.{r}.fetch")).unwrap_or_default();
            !fetch.lines().any(|l| {
                let src = l.trim_start_matches('+').split(':').next().unwrap_or("");
                src == "refs/*" || src.starts_with("refs/5w/")
            })
        })
        .map(str::to_string)
        .collect()
}

/// Every task's review events, finished rounds included, by id and oldest
/// first: one walk of both namespaces, for `audit` and `ship`. Each ref's chain
/// is read as `log` reads it, so a message on the submitted work is no event,
/// and one the trunk cut short comes from a second walk without it. An error
/// names the ref git could not read, or holds only the end of: short of it, a
/// rejection may be missing.
pub fn all_logs(repo: &Repo) -> Result<HashMap<u64, Vec<Event>>, Unread> {
    let p = &repo.primary;
    let trunk = format!("refs/heads/{}", repo.trunk);
    // A clone may hold the trunk only as `origin/<trunk>`.
    let not = git::rev(p, &trunk).map(|_| trunk.as_str());
    let tips = git::review_tips(p).map_err(|e| unread(repo, not, &e))?;
    let read = |not| match git::review_events(p, not) {
        Ok(text) => Ok(logs_of(&text, &tips)),
        Err(e) => Err(unread(repo, not, &e)),
    };
    let mut logs = read(not)?;
    if not.is_some() && logs.iter().any(|l| l.cut) {
        // Only theirs: below another's opener lies work, whose messages a history
        // rewrite can make read as events.
        for (l, whole) in logs.iter_mut().zip(read(None)?) {
            if l.cut {
                *l = whole;
            }
        }
    }
    let ends = |l: &RefLog| Some(l.root.as_ref()?.commit.clone());
    let written = git::written_parents(p, &logs.iter().filter_map(ends).collect::<Vec<_>>());
    let written = written.map_err(|e| unread(repo, None, &e))?;
    if let Some(l) = logs.iter().find(|l| shallow_end(l, &written)) {
        return Err(Unread {
            what: format!(
                "this clone is shallow and holds only the end of {}",
                git::esc_text(&l.name)
            ),
            // Under `--refmap=` no configured refspec moves the local review refs.
            fix: "fetch the rest (`git fetch --unshallow --no-tags --refmap= <remote> '+refs/5w/*:refs/restored/*'` leaves unpushed reviews as they are)",
        });
    }
    let mut out: HashMap<u64, Vec<Event>> = HashMap::new();
    for l in logs {
        out.entry(l.id).or_default().extend(l.events);
    }
    Ok(out)
}

/// Why the review logs were not read whole, and what mends that.
pub struct Unread {
    pub what: String,
    pub fix: &'static str,
}

/// Whether a chain that ends at a commit without parents does so only because the
/// clone is shallow there: as `written`, the commit names some. One that opens its
/// review is the end all the same (`walk`).
fn shallow_end(l: &RefLog, written: &HashMap<String, Vec<String>>) -> bool {
    let Some(root) = &l.root else {
        return false;
    };
    let Some(parents) = written.get(&root.commit) else {
        return true;
    };
    let opens = |at: &String| parents.len() == 1 && parents[0].starts_with(&at.to_lowercase());
    !parents.is_empty() && !root.at.as_ref().is_some_and(opens)
}

/// Why the review refs could not be read, naming the first that fails alone: git
/// names a missing commit below a tip by its hash only.
fn unread(repo: &Repo, not: Option<&str>, err: &str) -> Unread {
    let p = &repo.primary;
    let not: Vec<&str> = not.into_iter().collect();
    let names = git::review_names(p).unwrap_or_default();
    let bad = names
        .lines()
        .find_map(|n| git::review_log(p, n, &not).err().map(|e| (n, e)));
    let (name, err) = match &bad {
        Some((n, e)) => (*n, e.as_str()),
        None => ("the review refs", err),
    };
    // Git's own words, without the command that `git` puts before them.
    let said = |l| {
        ["error: ", "fatal: "]
            .iter()
            .find_map(|w| str::find(l, w).map(|i| &l[i..]))
    };
    let why = err.lines().find_map(said).or(err.lines().next());
    let why = why.unwrap_or("").trim();
    Unread {
        what: format!(
            "cannot read {} ({})",
            git::esc_text(name),
            git::esc_text(why)
        ),
        fix: "repair that ref (fetching over it drops a rejection not pushed yet)",
    }
}

/// One review ref's events, oldest first, and whether its chain ran on to a commit
/// that was not read.
struct RefLog {
    id: u64,
    name: String,
    events: Vec<Event>,
    cut: bool,
    root: Option<Root>,
}

/// Each ref in `git::review_tips`' text, in its order, read from the commits in
/// `git::review_events`'.
fn logs_of(text: &str, tips: &str) -> Vec<RefLog> {
    let mut out = Vec::new();
    let commits: HashMap<&str, Logged> = text
        .split('\x01')
        .filter_map(logged)
        .map(|c| (c.0, c))
        .collect();
    // The finished rounds' refs sort first, and a live one of the same task may
    // chain onto them.
    let mut seen = HashSet::new();
    for line in tips.lines() {
        let mut words = line.split_whitespace();
        let (Some(name), Some(tip)) = (words.next(), words.next_back()) else {
            continue;
        };
        let Some(id) = name
            .rsplit('/')
            .next()
            .and_then(|t| t.parse::<u64>().ok())
            .filter(|id| name == ref_name(*id) || name == log_ref_name(*id))
        else {
            continue;
        };
        let mut at = tip;
        let (mut events, next, root) = walk(
            tip,
            std::iter::from_fn(|| {
                let c = commits.get(at)?;
                at = c.1.split(' ').next().unwrap_or("");
                seen.insert((id, c.0)).then_some(*c)
            }),
            id,
        );
        let cut = next.is_some_and(|n| !seen.contains(&(id, n)));
        events.reverse();
        out.push(RefLog {
            id,
            name: name.to_string(),
            events,
            cut,
            root,
        });
    }
    out
}

/// A closed row whose review never ended: `doctor`'s line, and what a failed
/// move leaves behind.
pub fn live_but_closed(repo: &Repo, closed: &[u64]) -> Vec<u64> {
    let mut out: Vec<u64> = latest(repo)
        .into_keys()
        .filter(|id| closed.contains(id))
        .collect();
    out.sort_unstable();
    out
}

/// The fetch refspec a clone needs to see reviews at all.
pub const FETCH_REFSPEC: &str = "+refs/5w/*:refs/5w/*";

/// Give every remote that lacks it the refspec, and name the ones changed.
/// `init` and `update-files` call this: `doctor` naming the fix is not the same
/// as making it, and adding it by hand is the raw git a 5w command should
/// absorb. Idempotent — a remote that already fetches the namespace is left
/// alone, so a second run adds nothing and a remote added later is caught by the
/// next one, or by `doctor`.
pub fn fetch_reviews(repo: &Repo) -> Vec<String> {
    let p = &repo.primary;
    let mut done = Vec::new();
    for r in unfetched_remotes(repo) {
        if git::config_add(p, &format!("remote.{r}.fetch"), FETCH_REFSPEC).is_ok() {
            done.push(r);
        }
    }
    done
}

/// Review refs that name no row in the queue or the archive: `doctor`'s line.
pub fn orphans(repo: &Repo, known: &[u64]) -> Vec<u64> {
    let mut out: Vec<u64> = latest(repo)
        .into_keys()
        .filter(|id| !known.contains(id))
        .collect();
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::push_command;

    #[test]
    fn a_remote_named_like_an_option_is_pushed_to_past_the_options() {
        assert_eq!(push_command("origin"), "git push origin");
        assert_eq!(push_command("--mirror"), "git push -- --mirror");
        assert_eq!(push_command("-x;y"), "git push -- '-x;y'");
    }
}
