use crate::bail;
use crate::git;
use crate::queue::{self, Kind, State, Task};
use crate::review;
use crate::store::{self, Repo};
use crate::util::{Res, Sty, parse_id, shell_word, short, truncate};
use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Read};
use std::path::Path;

mod status;

pub const USAGE: &str = concat!(
    "\
usage: 5w <command> [args]
example  5w ready level:1

read
  ready [filters] [out]   unblocked delegable work, easiest first (default)
  next [filters] [out]    the first ready task, with its body
  ls [filters] [out]      open and submitted tasks
  status [filters] [out]  who each open row waits on, and the state of its branch
  blocked | levels | all  what waits on what · counts · every queued task
  show <id> [--json]      one task, archived ones included; --json: body, needs, unmet are arrays (body: one string per line)
  delegate <id> [--agent <name>] [--param <key>=<value>]...   the brief for whoever does it; flags go in it, nothing is stored
  review [--checklist] [--json|--ids]   submitted work, with drift since submit
  pending                 what waits for the owner, in every repository the allowlist names
  doctor                  check the file
  audit [--since <rev|date>] [--json]   how this repository has used 5W, from its history

write (a queue edit commits itself to the trunk, and only itself)
  add <text> [fields] [--body <text>|-]   over-long text is split into title + body
  ask <from-id> <text> [--rec <text>]   worker: file an owner question linked to the task that raised it
  set <id> <area|level|lane|needs|from|branch|body> <value|->   body also --append <text|-> | --clear; body - reads stdin; other fields: - clears
  submit <id> [branch] [--agent <name>] [--model <id>] [--param <key>=<value>]...   worker: hand it back, saying who did it (writes the review ref, not a commit)
  accept <id>... [--at <rev>] [--force]   several ids: one commit; a refusal accepts none
  accept --by-rule <id> [--dry-run]   land it if the owner's grant and the evidence say so
  reviewed <id> --at <commit>   reviewer, in another session than the author's: say that commit is good
  reject <id> <reason>    send it back (writes the review ref, not a commit)
  done <id> --<close> [answer]   close without review; flag per lane (--self, --decided <answer>)
  open <id>
  archive                 move closed tasks to the archive file
  split [--all]           shorten over-long titles into title + body
  batch                   write commands from stdin, one per line: one commit, or none if any refuses
  grant <repo>... --check <command> [--owner-path <path>]...   print the grant accept --by-rule needs, for the owner to install

protocol (PROTOCOL.md — the rules, for editing without the tool)
  lint [--staged | <rev> | <a>..<b>]   check queue edits follow it
  hook install | uninstall [pre-commit | pre-receive]   `lint --staged` hook, or the pre-receive check
  update-files [--pin] [--force]       refresh PROTOCOL.md and hooks to this 5w; --pin sets requires
                                       (--force replaces a PROTOCOL.md this 5w cannot date)
  version [--latest]                   this 5w; --latest also the newest release (changes nothing)
  self-update [--latest]               install the 5w requires pins, signature and sum checked; or the newest
  ci --base --head --ref|--branch      the forge-neutral check for CI and pre-receive
  ci --event submit|accept --branch    a change request's events as queue edits, from CI

feedback about 5W itself
  report <what happened>               save a report locally (last failure attached); nothing is sent
  report list | show | send [--gh|--print] | rm

branches
  wt <new|add|ls|path|rm|prune|link|install|setup|discard-copy>
  wt rebase [branch] [--continue|--abort]   replay a worktree's branch on its parent, from outside a sandbox
  wt unstage [branch]     put a worktree's index back to HEAD, from outside a sandbox
  commit [branch] -m <msg> (--all | -- <path>...)   commit in a worktree from outside a sandbox
  ship [branch] [--sync] [--ff | -m msg] [--discard-ignored] [--force]
  init

filters  @area !level >lane — or area:x level:n lane:x (no quoting)
out      --json  --ids  --limit N  --full  --no-color (any command; also NO_COLOR, TERM=dumb)
ids      14 or #14. Output is compact when not on a terminal or FIVEW_AGENT=1.
docs     ",
    env!("CARGO_PKG_REPOSITORY"),
    "#readme"
);

/// One command's help: its entry from `USAGE`, and the footer lines that entry
/// refers to (filters, out, ids), so the two can never drift. `None` for a
/// command `USAGE` does not list.
pub fn command_usage(cmd: &str) -> Option<String> {
    let cmd = match cmd {
        "list" => "ls",
        "reopen" => "open",
        c => c,
    };
    let (body, footer) = USAGE.split_once("\n\nfilters ")?;
    let entry = body.lines().find(|l| {
        let Some(spec) = l.strip_prefix("  ") else {
            return false;
        };
        let names = spec.split("  ").next().unwrap_or("");
        let parts: Vec<&str> = names.split(" | ").collect();
        if parts.iter().all(|p| !p.contains(' ')) {
            parts.contains(&cmd)
        } else {
            names.split(' ').next() == Some(cmd)
        }
    })?;
    let mut out = format!("usage: 5w {}", entry.trim());
    for f in format!("filters {footer}").lines() {
        let key = f.split(' ').next().unwrap_or("");
        let wanted = match key {
            "filters" => entry.contains("[filters]"),
            "out" => entry.contains("[out]"),
            "ids" => entry.contains("<id>"),
            _ => false,
        };
        if wanted {
            out.push('\n');
            out.push_str(f);
        }
    }
    Some(out)
}

// --- options ---------------------------------------------------------------------------

#[derive(Default)]
struct Opts {
    area: Option<String>,
    level: Option<u8>,
    lane: Option<String>,
    json: bool,
    ids: bool,
    limit: Option<usize>,
    compact: bool,
    /// `--full` given: JSON rows carry every field, not just the list's six.
    full: bool,
    flags: Vec<String>,
}

fn opts(args: &[String]) -> Res<Opts> {
    let mut o = Opts {
        compact: compact_default(),
        ..Default::default()
    };
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "--json" => o.json = true,
            "--ids" => o.ids = true,
            "--full" => {
                o.compact = false;
                o.full = true;
            }
            "--limit" => {
                let n = args.get(i + 1).ok_or("--limit needs a number")?;
                o.limit = Some(n.parse().map_err(|_| format!("bad --limit {n}"))?);
                i += 1;
            }
            f if f.starts_with("--") => o.flags.push(f.to_string()),
            _ => {
                if let Some(v) = a.strip_prefix('@').or_else(|| a.strip_prefix("area:")) {
                    o.area = Some(v.into());
                } else if let Some(v) = a.strip_prefix('!').or_else(|| a.strip_prefix("level:")) {
                    o.level = Some(v.parse().map_err(|_| format!("bad level {a}"))?);
                } else if let Some(v) = a.strip_prefix('>').or_else(|| a.strip_prefix("lane:")) {
                    o.lane = Some(v.into());
                } else {
                    bail!("unknown filter {a:?} (want @area !level >lane)");
                }
            }
        }
        i += 1;
    }
    Ok(o)
}

/// Compact unless a person is looking: stdout a terminal and FIVEW_AGENT unset.
pub fn compact_default() -> bool {
    match std::env::var("FIVEW_AGENT").as_deref() {
        Ok("0") => false,
        Ok(_) => true,
        Err(_) => !std::io::stdout().is_terminal(),
    }
}

// --- the loaded queue --------------------------------------------------------------------

struct Q<'a> {
    repo: &'a Repo,
    tasks: Vec<Task>,
    archived: Vec<Task>,
    done: HashSet<u64>,
    /// The last review event of each task that has one.
    events: HashMap<u64, review::Event>,
    sty: Sty,
}

impl<'a> Q<'a> {
    fn load(repo: &'a Repo) -> Res<Q<'a>> {
        let mut tasks = queue::parse(&repo.load()?);
        // The file holds a row's birth and its death; its review ref holds what
        // happened in between (`review`).
        let events = review::overlay(repo, &mut tasks);
        let archived = queue::parse(&repo.load_archive()?);
        let mut both = tasks.clone();
        both.extend(archived.iter().cloned());
        let dup = queue::duplicates(&tasks);
        let dup_archived = queue::duplicates(&archived);
        let cross: Vec<u64> = archived
            .iter()
            .filter(|a| tasks.iter().any(|t| t.id == a.id))
            .map(|a| a.id)
            .collect();
        if !dup.is_empty() || !dup_archived.is_empty() || !cross.is_empty() {
            // Conflict markers hold both sides' rows: the conflict is the fix.
            if let Some(w) = repo.trunk_checkout()? {
                store::refuse_unmerged(repo, &w)?;
            }
            let mut parts = Vec::new();
            for (id, a, b) in dup {
                parts.push(format!("#{id} lines {a} and {b} of {}", repo.cfg.file));
            }
            for (id, a, b) in dup_archived {
                parts.push(format!("#{id} lines {a} and {b} of {}", repo.cfg.archive));
            }
            for id in cross {
                parts.push(format!(
                    "#{id} in both {} and {}",
                    repo.cfg.file, repo.cfg.archive
                ));
            }
            let missed = match store::behind(repo, true) {
                Some(b) => format!(
                    "; the trunk checkout missed a commit to {} — {}",
                    repo.trunk, b.remedy
                ),
                None => String::new(),
            };
            return Err(format!(
                "duplicate ids — fix before anything else: {}{missed}",
                parts.join("; ")
            ));
        }
        let done = both
            .iter()
            .filter(|t| t.state == State::Done)
            .map(|t| t.id)
            .collect();
        Ok(Q {
            repo,
            tasks,
            archived,
            done,
            events,
            sty: Sty::new(),
        })
    }

    fn get(&self, id: u64) -> Res<&Task> {
        self.tasks
            .iter()
            .chain(&self.archived)
            .find(|t| t.id == id)
            .ok_or_else(|| format!("no task #{id}"))
    }

    /// Who did the work `t` has in review, as its submit says.
    fn worker(&self, t: &Task) -> review::Worker {
        self.events
            .get(&t.id)
            .filter(|_| t.state == State::Review)
            .map(|e| e.worker.clone())
            .unwrap_or_default()
    }

    /// `worker` as JSON members, each with its leading comma; what is unknown is
    /// left out.
    fn worker_json(&self, t: &Task) -> String {
        let w = self.worker(t);
        let mut out = String::new();
        for (name, v) in [("agent", &w.agent), ("model", &w.model)] {
            if let Some(v) = v {
                out += &format!(",\"{name}\":{}", js(v));
            }
        }
        if !w.params.is_empty() {
            let params: Vec<String> = w
                .params
                .iter()
                .map(|(k, v)| format!("{}:{}", js(k), js(v)))
                .collect();
            out += &format!(",\"params\":{{{}}}", params.join(","));
        }
        out
    }

    fn is_archived(&self, id: u64) -> bool {
        self.archived.iter().any(|t| t.id == id)
    }

    fn lane<'t>(&'t self, t: &'t Task) -> &'t str {
        t.lane.as_deref().unwrap_or(&self.repo.cfg.default_lane)
    }

    fn unmet(&self, t: &Task) -> Vec<u64> {
        t.needs
            .iter()
            .copied()
            .filter(|n| !self.done.contains(n))
            .collect()
    }

    fn delegable(&self, t: &Task) -> bool {
        self.repo
            .cfg
            .lane(self.lane(t))
            .map(|l| l.delegable)
            .unwrap_or(false)
    }

    fn matches(&self, t: &Task, o: &Opts) -> bool {
        o.area.as_ref().is_none_or(|a| t.area.as_ref() == Some(a))
            && o.level.is_none_or(|l| t.level == Some(l))
            && o.lane.as_ref().is_none_or(|l| self.lane(t) == l)
    }

    fn ready(&self, o: &Opts) -> Vec<&Task> {
        let mut v: Vec<&Task> = self
            .tasks
            .iter()
            .filter(|t| t.state == State::Open)
            .filter(|t| o.lane.is_some() || self.delegable(t))
            .filter(|t| self.matches(t, o) && self.unmet(t).is_empty())
            .collect();
        v.sort_by_key(|t| (t.level.unwrap_or(9), t.id));
        v
    }

    /// One line per task. Compact: `#14 !3 @faces title [branch] >lane — note`.
    fn row(&self, t: &Task, note: &str, o: &Opts) {
        let s = &self.sty;
        let lane = self.lane(t);
        let lane = if lane != self.repo.cfg.default_lane {
            format!(" >{lane}")
        } else {
            String::new()
        };
        let branch = t
            .branch
            .as_ref()
            .map(|b| format!(" [{b}]"))
            .unwrap_or_default();
        if o.compact {
            let level = t.level.map(|l| format!(" !{l}")).unwrap_or_default();
            let area = t
                .area
                .as_ref()
                .map(|a| format!(" @{a}"))
                .unwrap_or_default();
            let max = self.repo.cfg.title_max;
            let len = t.text.chars().count();
            let title = if max > 0 && len > max {
                format!(
                    "{}(+{} chars: {} show {})",
                    truncate(&t.text, max),
                    len - max,
                    self.repo.cfg.cmd_tasks,
                    t.id
                )
            } else {
                t.text.clone()
            };
            let body = if t.body.is_empty() { "" } else { " +" };
            let note = if note.is_empty() {
                String::new()
            } else {
                format!(" — {note}")
            };
            println!("#{}{level}{area} {title}{body}{branch}{lane}{note}", t.id);
            return;
        }
        let area = t.area.as_ref().map(|a| format!("@{a}")).unwrap_or_default();
        let mut out = format!(
            "  {} {:<9} {}",
            s.bold(&format!("#{:<3}", t.id)),
            area,
            t.text
        );
        out += &s.dim(&format!("{branch}{lane}"));
        if !t.body.is_empty() {
            out += &s.dim(" +body");
        }
        if !note.is_empty() {
            out += &format!(" {}", s.red(note));
        }
        println!("{out}");
    }

    /// One task as a JSON object. A list row (`full` false) carries what the
    /// text row shows — id, state, level, area, title, branch, unmet, rework;
    /// `full` adds lane, kind and needs, and `body` the body and the review fields.
    fn json(&self, t: &Task, full: bool, body: bool) -> String {
        let opt = |v: &Option<String>| v.as_ref().map(|s| js(s)).unwrap_or("null".into());
        let ids = |v: &[u64]| {
            format!(
                "[{}]",
                v.iter()
                    .map(|i| i.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            )
        };
        let state = match t.state {
            State::Open => "open",
            State::Review => "review",
            State::Done => "done",
        };
        let level = t.level.map(|l| l.to_string()).unwrap_or("null".into());
        if !full {
            return format!(
                "{{\"id\":{},\"state\":\"{state}\",\"level\":{level},\"area\":{},\"title\":{},\"branch\":{},\"unmet\":{},\"rework\":{}}}",
                t.id,
                opt(&t.area),
                js(&t.text),
                opt(&t.branch),
                ids(&self.unmet(t)),
                opt(&t.rework),
            );
        }
        let mut out = format!(
            "{{\"id\":{},\"state\":\"{state}\",\"level\":{level},\"area\":{},\"lane\":{},\"kind\":{},\"title\":{},\"branch\":{},\"needs\":{},\"unmet\":{},\"rework\":{}",
            t.id,
            opt(&t.area),
            js(self.lane(t)),
            js(self
                .repo
                .cfg
                .lane(self.lane(t))
                .map(|l| l.kind.name())
                .unwrap_or("unknown")),
            js(&t.text),
            opt(&t.branch),
            ids(&t.needs),
            ids(&self.unmet(t)),
            opt(&t.rework),
        );
        if let Some(f) = t.from {
            out += &format!(",\"from\":{f}");
        }
        if body {
            out += &format!(
                ",\"body\":[{}],\"via\":{},\"submitted\":{},\"reviewed\":{},\"archived\":{}",
                t.body.iter().map(|l| js(l)).collect::<Vec<_>>().join(","),
                opt(&t.via),
                opt(&t.submitted),
                opt(&t.reviewed),
                self.is_archived(t.id)
            );
            if let Some(a) = &t.answer {
                out += &format!(",\"answer\":{}", js(a));
            }
            if let Some(b) = &t.by {
                out += &format!(",\"by\":{}", js(b));
            }
            out += &self.worker_json(t);
        }
        out + "}"
    }

    /// Rows, ids or JSON lines for a list, honouring --limit.
    fn list(&self, rows: Vec<(&Task, String)>, o: &Opts) -> usize {
        let n = rows.len();
        let shown = o.limit.unwrap_or(n).min(n);
        for (t, note) in rows.into_iter().take(shown) {
            if o.json {
                println!("{}", self.json(t, o.full, false));
            } else if o.ids {
                println!("{}", t.id);
            } else {
                self.row(t, &note, o);
            }
        }
        if shown < n && !o.json && !o.ids {
            println!("… {} more (--limit)", n - shown);
        }
        n
    }
}

pub fn js(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            '\t' => out += "\\t",
            // What the printer would escape its own way, which is not JSON, too.
            c if crate::out::hidden(c) => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    out += &format!("\\u{unit:04x}");
                }
            }
            c => out.push(c),
        }
    }
    out + "\""
}

/// Submit and accept cannot tell who is typing, so on a lane whose work only a
/// person (manual) or the owner (decision) can do, they say so rather than
/// refuse: an owner decision can legitimately arrive as a branch.
fn warn_not_delegable(repo: &Repo, t: &Task, what: &str) {
    let name = t.lane.as_deref().unwrap_or(&repo.cfg.default_lane);
    if let Some(l) = repo.cfg.lane(name)
        && !l.kind.delegable()
    {
        let who = if l.kind == crate::config::LaneKind::Manual {
            "a person, by hand,"
        } else {
            "the owner"
        };
        eprintln!(
            "note: #{} is >{} ({}): only {who} can have done this — {what} only if that is so",
            t.id,
            l.name,
            l.kind.name()
        );
    }
}

/// `ship` folding the close into its landing settles the row there, so the
/// review ends there too (`accept_one`'s `fold` leaves it alone).
pub fn end_review_after_landing(repo: &Repo, id: u64) {
    end_review(repo, id);
}

/// End `id`'s review once the row that settles it is committed. A move that
/// fails is said and not fatal: the row is what counts, and `doctor` reports the
/// ref left over.
fn end_review(repo: &Repo, id: u64) {
    if let Err(e) = review::close(repo, id) {
        eprintln!(
            "warning: #{id}'s review ref did not end ({e}); `{} doctor`",
            repo.cfg.cmd_tasks
        );
    }
}

/// The task as the committed queue has it, under the lock.
fn committed(t: Option<&Task>, id: u64) -> Res<&Task> {
    t.ok_or_else(|| format!("#{id} is not on the trunk's queue"))
}

fn open_only(t: Option<&Task>, id: u64, tasks: &str) -> Res<()> {
    if committed(t, id)?.state == State::Done {
        bail!("#{id} is closed; `{tasks} open {id}` first");
    }
    Ok(())
}

fn ids_str(v: &[u64]) -> String {
    v.iter()
        .map(|i| format!("#{i}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The out flags a list command takes.
const OUT: &[&str] = &["--json", "--ids", "--limit", "--full"];

/// The flags each command takes, for the commands whose arguments are never
/// free text; `None` for those that check their own (`add`, `accept`, `done`,
/// `submit`) or take text that may start with `--` (`reject`, `set`).
fn flags_of(cmd: &str) -> Option<&'static [&'static str]> {
    Some(match cmd {
        "ready" | "next" | "ls" | "list" | "blocked" | "all" | "status" => OUT,
        "show" => &["--json"],
        "review" => &["--checklist", "--json", "--ids", "--full"],
        "split" => &["--all"],
        "ask" => &["--rec"],
        "delegate" => &["--agent", "--param"],
        "branch" | "doctor" | "levels" | "archive" | "open" | "reopen" | "batch" => &[],
        _ => return None,
    })
}

/// A refusal for a `--flag` the command does not take: a flag that did nothing
/// must not look as if it worked.
pub fn unknown_flag(repo: &Repo, cmd: &str, flag: &str) -> String {
    format!(
        "unknown flag {flag} for {cmd} ({} {cmd} --help)",
        repo.cfg.cmd_tasks
    )
}

pub fn run(repo: &Repo, cmd: &str, args: &[String]) -> Res<()> {
    if let Some(takes) = flags_of(cmd)
        && let Some(f) = args
            .iter()
            .find(|a| a.starts_with("--") && !takes.contains(&a.as_str()))
    {
        return Err(unknown_flag(repo, cmd, f));
    }
    // The queue is read and written under the config the trunk commits, as the
    // hook and ci judge it, saying so when the checkout's copy differs. Doctor
    // reports on the checkout as it stands, and notes the difference itself.
    let (judged, note) = match cmd {
        "doctor" => (None, None),
        _ => crate::lint::under_committed_rules(repo),
    };
    crate::lint::hold_note(note.filter(|_| !store::batching()));
    let repo = judged.as_ref().unwrap_or(repo);
    let res = match cmd {
        "ready" => ready(repo, args),
        "next" => next(repo, args),
        "ls" | "list" => ls(repo, args),
        "blocked" => blocked(repo, args),
        "levels" => levels(repo),
        "status" => status::run(repo, args),
        "all" => all(repo, args),
        "show" => show(repo, args),
        "delegate" => delegate(repo, args),
        "branch" => branch(repo, arg(args, 0, "branch <id>")?),
        "doctor" => doctor(repo),
        "add" => add(repo, args),
        "ask" => ask(repo, args),
        "set" => set(repo, args),
        "submit" => submit(repo, args),
        "review" => review(repo, args),
        "accept" => accept(repo, args),
        "reviewed" => crate::rule::reviewed(repo, args),
        "pending" => crate::rule::pending_here(repo),
        "reject" => reject(repo, args),
        "done" => done(repo, args),
        "open" | "reopen" => reopen(repo, arg(args, 0, "open <id>")?),
        "archive" => archive(repo),
        "split" => split(repo, args),
        "batch" => batch(repo, args),
        _ => bail!("unknown command: {cmd} (5w help)"),
    };
    crate::lint::noted(res)
}

fn arg<'a>(args: &'a [String], i: usize, usage: &str) -> Res<&'a str> {
    args.get(i)
        .map(|s| s.as_str())
        .ok_or_else(|| format!("usage: 5w {usage}"))
}

/// The arguments of `cmd` that are not flags, and who did the work as its flags
/// say: `--agent`, `--param` and, where the caller is the one who can know it,
/// `--model`. Every value is checked here, before anything is written: `parse`
/// lets a later line win, so a newline let through could turn a submit into a
/// reject.
fn worker_flags<'a>(
    repo: &Repo,
    cmd: &str,
    args: &'a [String],
    takes_model: bool,
) -> Res<(Vec<&'a String>, review::Worker)> {
    let mut rest = Vec::new();
    let mut w = review::Worker::default();
    let shown = |v: &str| format!("\"{}\"", crate::util::shown(v, 80));
    let checked = |flag: &str, v: &str| {
        if crate::config::is_worker_value(v) {
            return Ok(v.to_string());
        }
        Err(format!(
            "{flag} {} is not a name: letters, digits and ._:/@+-[] only, starting with a letter or digit, 80 at most — or leave it out",
            shown(v)
        ))
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let flag = a.as_str();
        if !matches!(flag, "--agent" | "--param") && !(takes_model && flag == "--model") {
            if flag.starts_with('-') {
                return Err(unknown_flag(repo, cmd, flag));
            }
            rest.push(a);
            continue;
        }
        let v = it
            .next()
            .ok_or_else(|| format!("{flag} needs a value ({} {cmd} --help)", repo.cfg.cmd_tasks))?;
        if flag == "--param" {
            let Some((k, value)) = v.split_once('=') else {
                bail!("--param {} is not <key>=<value>", shown(v));
            };
            if !crate::config::is_param_key(k) {
                bail!(
                    "--param key {} is not a key: a-z, 0-9, _ and - only, starting with a letter, 32 at most",
                    shown(k)
                );
            }
            let value = checked(&format!("--param {k}"), value)?;
            if w.params.iter().any(|p| p.0 == k) {
                bail!("--param {k} is given twice");
            }
            w.params.push((k.to_string(), value));
            continue;
        }
        let slot = if flag == "--agent" {
            &mut w.agent
        } else {
            &mut w.model
        };
        if slot.replace(checked(flag, v)?).is_some() {
            bail!("{flag} is given twice");
        }
    }
    params_fit(&w)?;
    Ok((rest, w))
}

fn params_fit(w: &review::Worker) -> Res<()> {
    if w.params.len() > review::MAX_PARAMS {
        bail!(
            "{} params: a submit carries {} at most",
            w.params.len(),
            review::MAX_PARAMS
        );
    }
    Ok(())
}

// --- reading ----------------------------------------------------------------------------

fn ready(repo: &Repo, args: &[String]) -> Res<()> {
    let o = opts(args)?;
    let q = Q::load(repo)?;
    let ready = q.ready(&o);
    let note = |t: &Task| {
        if t.rework.is_some() {
            "sent back".to_string()
        } else {
            String::new()
        }
    };
    if o.json || o.ids || o.compact {
        q.list(ready.iter().map(|t| (*t, note(t))).collect(), &o);
    } else {
        let mut last = None::<Option<u8>>;
        let limit = o.limit.unwrap_or(usize::MAX);
        for t in ready.iter().take(limit) {
            if last != Some(t.level) {
                let label = t.level.map(|l| format!("!{l}")).unwrap_or("!-".into());
                print!(
                    "\n{}  {}\n",
                    q.sty.bold(&label),
                    crate::out::line(&repo.cfg.tier(t.level))
                );
                last = Some(t.level);
            }
            q.row(t, &note(t), &o);
        }
    }
    if o.json || o.ids {
        return Ok(());
    }
    if ready.is_empty() {
        println!("(nothing ready)");
    }
    let open: Vec<&Task> = q.tasks.iter().filter(|t| t.state == State::Open).collect();
    let mut parts = vec![format!("{} ready", ready.len())];
    for l in repo.cfg.lanes.iter().filter(|l| !l.delegable) {
        let n = open.iter().filter(|t| q.lane(t) == l.name).count();
        if n > 0 {
            parts.push(format!("{n} >{}", l.name));
        }
    }
    let blocked = open.iter().filter(|t| !q.unmet(t).is_empty()).count();
    parts.push(format!("{blocked} blocked"));
    let review = q.tasks.iter().filter(|t| t.state == State::Review).count();
    if review > 0 {
        parts.push(format!("{review} in review"));
    }
    let mut line = parts.join(" · ");
    if let Some(t) = ready.first() {
        line.push_str(&format!(" → {} delegate {}", repo.cfg.cmd_tasks, t.id));
    }
    if o.compact {
        println!("{line}")
    } else {
        print!("\n{}\n", q.sty.dim(&line))
    }
    Ok(())
}

fn next(repo: &Repo, args: &[String]) -> Res<()> {
    let o = opts(args)?;
    let q = Q::load(repo)?;
    let Some(t) = q.ready(&o).into_iter().next() else {
        bail!("nothing ready under those filters");
    };
    if o.json {
        println!("{}", q.json(t, true, true));
    } else if o.ids {
        println!("{}", t.id);
    } else {
        print_task(&q, t);
        println!("→ {} delegate {}", repo.cfg.cmd_tasks, t.id);
    }
    Ok(())
}

fn ls(repo: &Repo, args: &[String]) -> Res<()> {
    let o = opts(args)?;
    let q = Q::load(repo)?;
    let rows = q
        .tasks
        .iter()
        .filter(|t| t.state != State::Done && q.matches(t, &o))
        .map(|t| {
            let mut notes = Vec::new();
            if t.state == State::Review {
                notes.push("in review".to_string());
            }
            let u = q.unmet(t);
            if !u.is_empty() {
                notes.push(format!("blocked by {}", ids_str(&u)));
            }
            if t.rework.is_some() {
                notes.push("sent back".into());
            }
            (t, notes.join(", "))
        })
        .collect();
    q.list(rows, &o);
    Ok(())
}

fn blocked(repo: &Repo, args: &[String]) -> Res<()> {
    let o = opts(args)?;
    let q = Q::load(repo)?;
    let rows = q
        .tasks
        .iter()
        .filter(|t| t.state == State::Open && q.matches(t, &o))
        .filter_map(|t| {
            let u = q.unmet(t);
            (!u.is_empty()).then(|| (t, format!("blocked by {}", ids_str(&u))))
        })
        .collect();
    q.list(rows, &o);
    Ok(())
}

fn levels(repo: &Repo) -> Res<()> {
    let q = Q::load(repo)?;
    let open: Vec<&Task> = q.tasks.iter().filter(|t| t.state == State::Open).collect();
    let mut parts = Vec::new();
    for lvl in [Some(1), Some(2), Some(3), Some(4), None] {
        let n = open
            .iter()
            .filter(|t| t.level == lvl && q.delegable(t))
            .count();
        if n > 0 {
            parts.push(format!(
                "!{} {n}",
                lvl.map(|l| l.to_string()).unwrap_or("-".into())
            ));
        }
    }
    println!("delegable by level: {}", parts.join(" · "));
    let lanes: Vec<String> = repo
        .cfg
        .lanes
        .iter()
        .filter_map(|l| {
            let n = open.iter().filter(|t| q.lane(t) == l.name).count();
            (n > 0).then(|| {
                if l.name == l.kind.name() {
                    format!(">{} {n}", l.name)
                } else {
                    format!(">{} ({}) {n}", l.name, l.kind.name())
                }
            })
        })
        .collect();
    println!("open by lane: {}", lanes.join(" · "));
    println!(
        "closed: {} in queue, {} archived",
        q.tasks.len() - open.len() - q.tasks.iter().filter(|t| t.state == State::Review).count(),
        q.archived.len()
    );
    Ok(())
}

fn all(repo: &Repo, args: &[String]) -> Res<()> {
    let o = opts(args)?;
    let q = Q::load(repo)?;
    let rows = q
        .tasks
        .iter()
        .filter(|t| q.matches(t, &o))
        .map(|t| (t, format!("[{}]", t.state.mark())))
        .collect();
    q.list(rows, &o);
    Ok(())
}

fn print_task(q: &Q, t: &Task) {
    let level = t.level.map(|l| format!(" !{l}")).unwrap_or_default();
    let area = t
        .area
        .as_ref()
        .map(|a| format!(" @{a}"))
        .unwrap_or_default();
    let archived = if q.is_archived(t.id) {
        ", archived"
    } else {
        ""
    };
    println!(
        "#{} [{}{archived}]{level}{area} >{}  {}",
        t.id,
        t.state.name(),
        q.lane(t),
        t.text
    );
    for l in &t.body {
        println!("  {l}");
    }
    let mut facts = Vec::new();
    if let Some(b) = &t.branch {
        facts.push(format!("branch {b}"));
    }
    if !t.needs.is_empty() {
        let u = q.unmet(t);
        let unmet = if u.is_empty() {
            String::new()
        } else {
            format!(" (unmet {})", ids_str(&u))
        };
        facts.push(format!("needs {}{unmet}", ids_str(&t.needs)));
    }
    let deps: Vec<u64> = q
        .tasks
        .iter()
        .filter(|d| d.needs.contains(&t.id))
        .map(|d| d.id)
        .collect();
    if !deps.is_empty() {
        facts.push(format!("blocks {}", ids_str(&deps)));
    }
    if let Some(f) = t.from {
        facts.push(format!("from #{f}"));
    }
    let raised: Vec<u64> = q
        .tasks
        .iter()
        .chain(&q.archived)
        .filter(|d| d.from == Some(t.id))
        .map(|d| d.id)
        .collect();
    if !raised.is_empty() {
        facts.push(format!("raised {}", ids_str(&raised)));
    }
    if let Some(s) = &t.submitted {
        facts.push(format!("submitted at {}", short(s)));
    }
    facts.extend(q.worker(t).facts());
    if let Some(r) = &t.reviewed {
        facts.push(format!("reviewed at {}", short(r)));
    }
    if let Some(v) = &t.via {
        facts.push(format!("via:{v}"));
    }
    if let Some(v) = &t.by {
        facts.push(format!("by:{v}"));
    }
    if !facts.is_empty() {
        println!("{}", facts.join(" · "));
    }
    if let Some(r) = &t.rework {
        println!("rework: {r}");
    }
    if let Some(a) = &t.answer {
        println!("answer: {a}");
    }
}

fn show(repo: &Repo, args: &[String]) -> Res<()> {
    let o = opts(&args.iter().skip(1).cloned().collect::<Vec<_>>())?;
    let q = Q::load(repo)?;
    let t = q.get(parse_id(arg(args, 0, "show <id>")?)?)?;
    if o.json {
        println!("{}", q.json(t, true, true));
    } else {
        print_task(&q, t);
    }
    Ok(())
}

pub fn suggested_branch(t: &Task) -> String {
    format!("{}/task-{}", t.area.as_deref().unwrap_or("work"), t.id)
}

fn branch(repo: &Repo, id: &str) -> Res<()> {
    let q = Q::load(repo)?;
    let t = q.get(parse_id(id)?)?;
    let b = t.branch.clone().unwrap_or_else(|| suggested_branch(t));
    let what = format!("#{}'s branch name", t.id);
    println!("{}", crate::out::exact(&what, Some(&b), &shell_word(&b))?);
    Ok(())
}

/// The id a section token names, marker and trailing dots dropped: `§17`, `17.`
/// and `#17` are `17`, `§22.1` is `22.1`, `#1183` is `1183`, `sect4` is `4`, `R7`
/// stays `R7`. `None` when the token is not a number or an `R` number, or, with
/// `marked_only`, when it carries no marker.
pub(crate) fn section_id(tok: &str, marked_only: bool) -> Option<String> {
    let t = tok.trim_end_matches('.');
    let (rest, marked) = match t
        .strip_prefix('#')
        .or_else(|| t.strip_prefix('§'))
        .or_else(|| t.strip_prefix("sect"))
    {
        Some(r) => (r, true),
        None => (t, false),
    };
    let (prefix, num) = match rest.strip_prefix('R') {
        Some(n) if !marked => ("R", n),
        _ => ("", rest),
    };
    let numeric = num.starts_with(|c: char| c.is_ascii_digit())
        && num.chars().all(|c| c.is_ascii_digit() || c == '.');
    let marked = marked || !prefix.is_empty();
    (numeric && (marked || !marked_only)).then(|| format!("{prefix}{num}"))
}

/// The id of a markdown heading, given its text after the heading's own `#`s
/// (`17. Faces`, `§17 Faces`, `#1183 — …`): the first token through `section_id`,
/// so a citation of any of those spellings finds the heading. `None` for a
/// heading that opens with a word.
pub(crate) fn heading_id(text: &str) -> Option<String> {
    section_id(text.split_whitespace().next()?, false)
}

/// `path.md §3`, `path.md#3`, `path.md #12`, `path.md R7`, `path.md sect4` — the
/// sections a brief points at, so a worker reads those rather than the whole file.
/// A section counts only when marked: `path.md (895 KB)` and `path.md 22` cite the
/// file alone.
fn refs(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let clean = |w: &str| {
        w.trim_matches(|c: char| "()[],;:'\"`".contains(c))
            .trim_end_matches(['.', ',', ';', ':', ')'])
            .to_string()
    };
    let mut out: Vec<String> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let w = clean(w);
        // `path.md#4` carries its first section on the file name.
        let (file, attached) = match w.find(".md").map(|p| p + 3) {
            Some(e) if w.len() > e => match section_id(&w[e..], true) {
                Some(_) => (w[..e].to_string(), Some(w[e..].to_string())),
                None => continue,
            },
            Some(_) => (w.clone(), None),
            None => continue,
        };
        let secs: Vec<String> = attached
            .into_iter()
            .chain(
                words[i + 1..]
                    .iter()
                    .map(|n| clean(n))
                    .take_while(|n| section_id(n, true).is_some()),
            )
            .collect();
        let r = if secs.is_empty() {
            file
        } else {
            format!("{file} {}", secs.join(" "))
        };
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

fn delegate(repo: &Repo, args: &[String]) -> Res<()> {
    let (rest, given) = worker_flags(repo, "delegate", args, false)?;
    let id = rest.first().ok_or("usage: 5w delegate <id>")?;
    let q = Q::load(repo)?;
    let t = q.get(parse_id(id)?)?;
    match t.state {
        State::Done => bail!("#{} is closed", t.id),
        State::Review => bail!("#{} is in review, not waiting on work", t.id),
        State::Open => {}
    }
    if let Some(l) = repo.cfg.lane(q.lane(t)).filter(|l| !l.delegable) {
        bail!(
            "#{} is >{} ({}): {}",
            t.id,
            l.name,
            l.kind.name(),
            l.refuse.as_deref().unwrap_or("not delegable")
        );
    }
    let u = q.unmet(t);
    if !u.is_empty() {
        eprintln!("warning: #{} is blocked by {}", t.id, ids_str(&u));
    }
    let branch = t.branch.clone().unwrap_or_else(|| suggested_branch(t));
    let exists = git::branch_exists(&repo.primary, &branch);
    let wt = if exists {
        git::worktree_of(&repo.primary, &branch)?
    } else {
        None
    };
    print!("{}", brief(&q, t, exists, wt.as_deref(), &given));
    Ok(())
}

/// The file a `delegate.context` or `area_docs` entry (`path` from the checkout's
/// root) cites for a task in `area`. A file entry is itself; a directory entry
/// (ending `/`) is `<dir>/<area>.md` where that exists, else the directory's
/// `README.md` or `index.md`, else nothing — never the directory.
fn resolve_doc(at: &Docs, path: &str, area: Option<&str>) -> Option<String> {
    // Before any stat: a path outside the checkout is not looked at.
    if !crate::config::doc_path_ok(path) {
        return None;
    }
    let Some(dir) = path.strip_suffix('/') else {
        return Some(path.to_string());
    };
    let own = area.map(|a| format!("{a}.md"));
    own.iter()
        .map(String::as_str)
        .chain(["README.md", "index.md"])
        .map(|f| format!("{dir}/{f}"))
        .find(|f| at.is_file(f))
}

/// Whether a brief may cite `rel` in `root`: a path inside it by its text and,
/// where it exists, where it leads, so no brief reads or names a file outside.
fn inside(root: &Path, rel: &str) -> bool {
    // Not there, or a link to nothing, reads as outside: not cited, so a
    // brief never tells whether a path outside exists.
    // Judged again where it leads: a link in the checkout can lead into `.git`.
    crate::config::doc_path_ok(rel)
        && crate::util::resolved_inside(root, rel)
            .zip(root.canonicalize().ok())
            .is_some_and(|(p, r)| {
                p.strip_prefix(r)
                    .is_ok_and(|p| crate::config::doc_path_ok(&p.to_string_lossy()))
            })
}

/// Where the docs that briefs cite are read.
enum Docs<'a> {
    /// A checkout's working copy.
    Checkout(&'a Path),
    /// The tree of the trunk's tip: a bare repository has no checkout of its
    /// own, and its trunk need not have a worktree. None: there is no trunk.
    Trunk(&'a Path, Option<String>),
}

impl<'a> Docs<'a> {
    fn of(repo: &'a Repo) -> Docs<'a> {
        match repo.bare {
            true => Docs::Trunk(
                &repo.primary,
                crate::lint::trunk_tip(&repo.primary, &repo.trunk),
            ),
            false => Docs::Checkout(&repo.primary),
        }
    }

    /// What `rel` names in the trunk's tree (`git::object_in`).
    fn object(dir: &Path, tip: Option<&str>, rel: &str) -> Option<(String, String, u64)> {
        if !crate::config::doc_path_ok(rel) {
            return None;
        }
        // git takes a tree path as written: no `./`, no doubled `/`.
        let parts: Vec<&str> = rel
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        git::object_in(dir, tip?, &parts.join("/"))
    }

    fn is_file(&self, rel: &str) -> bool {
        match self {
            Docs::Checkout(root) => inside(root, rel) && root.join(rel).is_file(),
            Docs::Trunk(dir, tip) => {
                Self::object(dir, tip.as_deref(), rel).is_some_and(|o| o.0 == "blob")
            }
        }
    }

    fn is_dir(&self, rel: &str) -> bool {
        match self {
            Docs::Checkout(root) => inside(root, rel) && root.join(rel).is_dir(),
            Docs::Trunk(dir, tip) => {
                Self::object(dir, tip.as_deref(), rel).is_some_and(|o| o.0 == "tree")
            }
        }
    }

    /// The size of the file `rel`, one `is_file` answered for.
    fn size(&self, rel: &str) -> Option<u64> {
        match self {
            Docs::Checkout(root) => std::fs::metadata(root.join(rel)).ok().map(|m| m.len()),
            Docs::Trunk(dir, tip) => Self::object(dir, tip.as_deref(), rel).map(|o| o.2),
        }
    }

    /// The headings of the doc `rel`; none when it cannot be read.
    fn headings(&self, rel: &str) -> Vec<crate::sections::Heading> {
        match self {
            Docs::Checkout(root) => crate::sections::load(root, rel).unwrap_or_default(),
            Docs::Trunk(dir, tip) => Self::object(dir, tip.as_deref(), rel)
                .filter(|o| o.0 == "blob" && o.2 <= crate::util::QUEUE_CAP)
                .and_then(|o| git::show_raw(dir, &o.1, &[]).ok().filter(|o| o.ok))
                .map(|o| crate::sections::headings(&o.stdout))
                .unwrap_or_default(),
        }
    }
}

/// The docs a brief for a task in `area` cites whole, resolved against `at`:
/// `delegate.context`, then the area's `area_docs` that exist.
fn cited_docs(at: &Docs, cfg: &crate::config::Config, area: Option<&str>) -> Vec<String> {
    let mut docs: Vec<String> = cfg
        .context_docs
        .iter()
        .filter_map(|d| resolve_doc(at, d, area))
        .filter(|f| at.is_file(f))
        .collect();
    if let Some(a) = area {
        // The entry itself is judged: joined to the area, `/x` reads as inside.
        for d in cfg
            .area_docs
            .iter()
            .filter(|d| crate::config::doc_path_ok(d))
        {
            if let Some(f) = resolve_doc(at, &format!("{a}/{d}"), area)
                .filter(|f| at.is_file(f) && !docs.contains(f))
            {
                docs.push(f);
            }
        }
    }
    docs
}

/// The citations in a task's `text` (see `refs`) of files `at` holds, a
/// file named bare that lives in a directory entry placed there.
fn task_refs(repo: &Repo, at: &Docs, area: Option<&str>, text: &str) -> Vec<String> {
    let cfg = &repo.cfg;
    let dirs: Vec<String> = cfg
        .context_docs
        .iter()
        .filter(|d| d.ends_with('/'))
        .cloned()
        .chain(area.into_iter().flat_map(|a| {
            cfg.area_docs
                .iter()
                .filter(|d| d.ends_with('/') && crate::config::doc_path_ok(d))
                .map(move |d| format!("{a}/{d}"))
        }))
        .collect();
    refs(text)
        .into_iter()
        .filter_map(|r| {
            let file = r.split(' ').next().unwrap_or_default();
            if at.is_file(file) {
                return Some(r);
            }
            dirs.iter()
                .find(|d| at.is_file(&format!("{d}{file}")))
                .map(|d| format!("{d}{r}"))
        })
        .collect()
}

/// One stderr line per section `text` cites that no heading has. A task may
/// cite one it is about to write, so this warns and never refuses.
fn warn_unresolved(repo: &Repo, area: Option<&str>, text: &str) {
    let at = Docs::of(repo);
    for r in task_refs(repo, &at, area, text) {
        let file = r.split(' ').next().unwrap_or_default();
        for s in crate::sections::unresolved(&at.headings(file), &r) {
            eprintln!("warning: {file} {s} — no such section (written anyway)");
        }
    }
}

/// The brief for an open, delegable task. `exists` says whether its branch is
/// already there and `wt` where its worktree is, which pick the setup step.
/// `given` is what the delegator says of the worker, for it to hand back.
fn brief(q: &Q, t: &Task, exists: bool, wt: Option<&Path>, given: &review::Worker) -> String {
    use std::fmt::Write;
    let repo = q.repo;
    let cfg = &repo.cfg;
    let lane_name = q.lane(t);
    let lane = cfg.lane(lane_name);
    let branch = t.branch.clone().unwrap_or_else(|| suggested_branch(t));
    let branch_w = shell_word(&branch);
    let setup = if !exists {
        format!("{} new {branch_w}", cfg.cmd_wt)
    } else if wt.is_some() {
        format!("# {branch_w} and its worktree exist — the last attempt is there")
    } else {
        format!("{} add {branch_w}", cfg.cmd_wt)
    };
    let area = t.area.as_deref();
    let at = Docs::of(repo);
    let docs = cited_docs(&at, cfg, area);
    let refs = task_refs(repo, &at, area, &format!("{} {}", t.text, t.body.join(" ")));
    // A branch cut before a doc was split or added lacks what the brief cites.
    let missing: Vec<&str> = wt
        .map(|w| {
            docs.iter()
                .map(String::as_str)
                .chain(refs.iter().filter_map(|r| r.split(' ').next()))
                .filter(|f| at.is_file(f) && !Docs::Checkout(w).is_file(f))
                .collect()
        })
        .unwrap_or_default();

    let hardened = crate::commit::gate("5w commit").is_ok();
    let mut out = String::new();
    let level = t.level.map(|l| format!(" !{l}")).unwrap_or_default();
    let area = t
        .area
        .as_ref()
        .map(|a| format!(" @{a}"))
        .unwrap_or_default();
    let _ = writeln!(out, "#{}{level}{area} >{lane_name}  {}", t.id, t.text);
    for l in &t.body {
        let _ = writeln!(out, "  {l}");
    }
    if let Some(r) = &t.rework {
        let _ = writeln!(
            out,
            "REWORK (last attempt sent back): {}",
            crate::out::line(r)
        );
    }
    if let Some(n) = lane.and_then(|l| l.note.as_ref()) {
        let _ = writeln!(out, "lane: {n}");
    }
    if !refs.is_empty() {
        // Read where the work happens: the worktree's copy, else `at`'s.
        let shown: Vec<String> = refs
            .iter()
            .map(|r| {
                let file = r.split(' ').next().unwrap_or_default();
                let own = wt
                    .map(Docs::Checkout)
                    .filter(|d| d.is_file(file))
                    .map(|d| d.headings(file));
                crate::sections::describe(&own.unwrap_or_else(|| at.headings(file)), r)
            })
            .collect();
        let _ = writeln!(
            out,
            "refs: {} — read these sections, not whole files",
            crate::git::esc_text(&shown.join(", "))
        );
    }
    if !docs.is_empty() {
        let shown: Vec<String> = docs.iter().map(|d| crate::git::esc_text(d)).collect();
        let _ = writeln!(out, "docs: {}", shown.join(", "));
    }
    if !missing.is_empty() {
        // What a sandboxed worker can run, where 5w can run it for them. It
        // replays on the recorded parent: stacked, the trunk's doc is not there.
        let stacked = crate::git::parent_of(&repo.primary, &branch)
            .filter(|p| *p != repo.trunk && crate::git::branch_exists(&repo.primary, p));
        let how = match (hardened, stacked) {
            (_, Some(p)) => format!(
                "it is stacked on {}: read them with git show {}:<path>",
                crate::git::esc_text(&p),
                crate::git::esc_text(&repo.trunk)
            ),
            (true, None) => format!("{} rebase {branch_w} first", cfg.cmd_wt),
            (false, None) => format!(
                "git rebase {} in its worktree first",
                shell_word(&repo.trunk)
            ),
        };
        let _ = writeln!(
            out,
            "rebase: {branch} lacks {} — {how}",
            crate::git::esc_text(&missing.join(", "))
        );
    }
    if !cfg.conventions.is_empty() {
        let _ = writeln!(out, "conventions: {}", cfg.conventions.join(", "));
    }
    let _ = writeln!(out, "tier: {}", cfg.tier(t.level));
    // Before the footer, so a project's own gets it too. Only the worker can know
    // its exact model; an alias changes meaning over time.
    let agent = match &given.agent {
        Some(a) => crate::util::shell_word(a),
        None => "<the agent name you were given, if any>".to_string(),
    };
    let params: String = given
        .params
        .iter()
        .map(|(k, v)| {
            let p = crate::util::shell_word(&format!("{k}={v}"));
            format!(" --param {p}")
        })
        .collect();
    let _ = writeln!(
        out,
        "record: add to submit: --agent {agent}{params} --model <your exact model id, if you know it>"
    );
    // Before the footer too. Only where these can run: unhardened they refuse.
    if hardened {
        let (c, w, b) = (&cfg.cmd_tasks, &cfg.cmd_wt, &branch_w);
        let _ = writeln!(
            out,
            "sandbox: where git cannot write .git, each a call of its own — \
             commit: {c} commit {b} -m <msg> --all; \
             behind or in conflict: {w} rebase {b}, then with --continue or --abort; \
             staged leftovers: {w} unstage {b}; \
             at the worktree's top, discard: git show HEAD:<path> > <path>; \
             undo <c>: git diff --binary --no-ext-diff <c>~ <c> | git apply -R, then commit; \
             no stash or amend: commit on top"
        );
    }
    let footer = cfg.brief_footer.clone().unwrap_or_else(|| {
        "steps:\n  {setup}\n  cd \"$({wt} path {branch})\"\n  work, commit, then: {tasks} submit {id} {branch}\n\
         rules: do not ship or close it. If 5w refuses something, the refusal names the fix;\n\
         a refusal that itself looks wrong: 5w report \"<what happened>\".\n"
            .to_string()
    });
    out += &filled(
        &footer,
        &[
            ("{setup}", &setup),
            ("{tasks}", &cfg.cmd_tasks),
            ("{ship}", &cfg.cmd_ship),
            ("{wt}", &cfg.cmd_wt),
            ("{id}", &t.id.to_string()),
            ("{branch}", &branch_w),
        ],
    );
    out
}

/// `template` with each placeholder replaced, in one pass: what is put in is not
/// looked at again, so a branch named `x{branch}` stays inside its quotes.
fn filled(template: &str, with: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        match with.iter().find(|(key, _)| rest.starts_with(key)) {
            Some((key, value)) => {
                out.push_str(value);
                rest = &rest[key.len()..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// What each open delegable task's brief costs a reader: `(id, bytes, estimated
/// tokens)`, largest first. For `audit`; one git call for all the branches.
pub fn brief_costs(repo: &Repo) -> Res<Vec<(u64, usize, usize)>> {
    let q = Q::load(repo)?;
    let branches: HashSet<String> = git::branches(&repo.primary)?
        .lines()
        .map(String::from)
        .collect();
    let trees: std::collections::HashMap<String, std::path::PathBuf> =
        git::worktrees(&repo.primary)?
            .into_iter()
            .filter_map(|w| Some((w.branch?, w.path)))
            .collect();
    let mut v: Vec<(u64, usize, usize)> = q
        .tasks
        .iter()
        .filter(|t| t.state == State::Open && q.delegable(t))
        .map(|t| {
            let b = t.branch.clone().unwrap_or_else(|| suggested_branch(t));
            let has = branches.contains(&b);
            let text = brief(
                &q,
                t,
                has,
                trees.get(&b).filter(|_| has).map(|p| p.as_path()),
                &review::Worker::default(),
            );
            (t.id, text.len(), crate::tokens::estimate(&text))
        })
        .collect();
    v.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)).then(a.0.cmp(&b.0)));
    Ok(v)
}

fn doctor(repo: &Repo) -> Res<()> {
    // A checkout config doctor cannot read the queue by may be an uncommitted edit.
    let d =
        doctor_findings(repo).map_err(|e| match crate::lint::under_committed_rules(repo).1 {
            Some(n) if !e.contains("uncommitted") => format!("{e} (note: {n})"),
            _ => e,
        })?;
    for p in &d.problems {
        println!("  {p}");
    }
    for n in &d.notes {
        println!("  note: {n}");
    }
    if d.problems.is_empty() {
        println!("  ok — {} queued, {} archived", d.queued, d.archived);
        Ok(())
    } else {
        bail!("{} problem(s)", d.problems.len())
    }
}

/// One note per `delegate.context` entry that names no file (an entry ending
/// `/`: no directory) where briefs read it (`Docs`), which leave it out. Missing
/// and leading out of the checkout read alike (`inside`), so the note
/// never tells whether a path outside exists. An entry that is outside by its
/// text is `skipped_doc_notes`'s.
fn missing_context_notes(repo: &Repo) -> Vec<String> {
    let at = Docs::of(repo);
    let place = match repo.bare {
        true => format!("{}'s commit", crate::git::esc_text(&repo.trunk)),
        false => "the checkout".to_string(),
    };
    repo.cfg
        .context_docs
        .iter()
        .filter(|d| crate::config::doc_path_ok(d))
        .filter(|d| {
            let rel = d.trim_end_matches('/');
            !if d.ends_with('/') {
                at.is_dir(rel)
            } else {
                at.is_file(rel)
            }
        })
        .map(|d| {
            let what = if d.ends_with('/') { "directory" } else { "file" };
            let d = crate::util::shown(d, 120);
            format!(
                "delegate.context lists {d}, which is no {what} in {place} (missing, or a link out of it or into .git), so briefs leave it out — fix the path or drop it"
            )
        })
        .collect()
}

/// One note per `delegate.context` or `area_docs` entry that no brief cites: a
/// path outside the checkout (absolute, with a `..`, or in `.git`), by key and
/// value. The path itself is never looked at.
fn skipped_doc_notes(cfg: &crate::config::Config) -> Vec<String> {
    [
        ("delegate.context", &cfg.context_docs),
        ("delegate.area_docs", &cfg.area_docs),
    ]
    .into_iter()
    .flat_map(|(k, v)| v.iter().map(move |d| (k, d)))
    .filter(|(_, d)| !crate::config::doc_path_ok(d))
    .map(|(k, d)| {
        format!(
            "{k} entry \"{}\" is skipped by every brief: not a relative path inside the checkout free of .., .git and control characters — fix it or drop it",
            crate::util::shown(d, 120)
        )
    })
    .collect()
}

/// One note per doc that briefs cite whole (`delegate.context`, and the area docs
/// of each area an open task uses) and that is over `delegate.doc_max_kb`.
fn heavy_doc_notes(repo: &Repo, tasks: &[Task]) -> Vec<String> {
    let cfg = &repo.cfg;
    if cfg.doc_max_kb == 0 {
        return vec![];
    }
    // What each brief resolves to: a directory entry's file, never the directory.
    let mut areas: Vec<Option<&str>> = tasks
        .iter()
        .filter(|t| t.state != State::Done)
        .map(|t| t.area.as_deref())
        .chain([None])
        .collect();
    areas.sort();
    areas.dedup();
    let at = Docs::of(repo);
    let docs: Vec<String> = areas
        .into_iter()
        .flat_map(|a| cited_docs(&at, cfg, a))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut notes = vec![];
    for d in docs {
        let Some(len) = at.size(&d) else {
            continue;
        };
        let kb = len / 1024;
        if kb > cfg.doc_max_kb as u64 && seen.insert(d.clone()) {
            notes.push(format!(
                "{} is {kb} KB and every brief cites it whole (limit {} KB, delegate.doc_max_kb) — cut it down, split it into a directory (an entry ending / cites <dir>/<area>.md, else its README.md or index.md), or drop it from delegate.context/area_docs",
                crate::git::esc_text(&d),
                cfg.doc_max_kb
            ));
        }
    }
    notes
}

/// What the section citations of open tasks resolve to where briefs read them (`Docs`): one note
/// per cited section that no heading has, or that several share (a brief takes
/// the first); one per doc cited by section with no id-shaped heading at all, in
/// place of a note per citation. Ids nothing cites may repeat freely — a doc may
/// number subsections afresh under each parent — and are not checked.
fn section_notes(repo: &Repo, tasks: &[Task]) -> Vec<String> {
    use std::collections::BTreeMap;
    let mut docs: BTreeMap<String, Vec<crate::sections::Heading>> = BTreeMap::new();
    let mut idless = std::collections::BTreeSet::new();
    let mut notes = vec![];
    let at = Docs::of(repo);
    for t in tasks.iter().filter(|t| t.state != State::Done) {
        let text = format!("{} {}", t.text, t.body.join(" "));
        for r in task_refs(repo, &at, t.area.as_deref(), &text) {
            let mut words = r.split(' ');
            let file = words.next().unwrap_or_default().to_string();
            let hs = docs
                .entry(file.clone())
                .or_insert_with(|| at.headings(&file));
            let secs: Vec<&str> = words.collect();
            if secs.is_empty() {
                continue;
            }
            if hs.iter().all(|h| h.id.is_none()) {
                idless.insert(file);
                continue;
            }
            for s in secs {
                let shared = crate::sections::all(hs, s);
                match shared.len() {
                    0 => notes.push(format!("#{} cites {file} {s}, which no heading has", t.id)),
                    1 => {}
                    k => {
                        let mut l: Vec<String> =
                            shared.iter().take(3).map(|h| h.line.to_string()).collect();
                        if k > 3 {
                            l.push("…".into());
                        }
                        notes.push(format!(
                            "#{} cites {file} {s}, which {k} headings share (lines {}) — the brief takes the first",
                            t.id,
                            l.join(", ")
                        ));
                    }
                }
            }
        }
    }
    for file in idless {
        notes.push(format!(
            "{file} is cited by section but no heading opens with an id (`## 17. Title`) — every such citation resolves to nothing"
        ));
    }
    notes
}

pub struct Doctor {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub queued: usize,
    pub archived: usize,
}

/// What `doctor` finds in the queue as it is now, without printing it.
pub fn doctor_findings(repo: &Repo) -> Res<Doctor> {
    let text = repo.load()?;
    let archive = repo.load_archive()?;
    let mut tasks = queue::parse(&text);
    review::overlay(repo, &mut tasks);
    let tasks = tasks;
    let archived = queue::parse(&archive);
    let mut problems = Vec::new();
    let mut say = |s: String| problems.push(s);
    for (id, a, b) in queue::duplicates(&tasks) {
        say(format!("#{id} appears twice: lines {a} and {b}"));
    }
    for (id, a, b) in queue::duplicates(&archived) {
        say(format!(
            "#{id} appears twice in {}: lines {a} and {b}",
            repo.cfg.archive
        ));
    }
    let mut marked = false;
    for (name, body) in [(&repo.cfg.file, &text), (&repo.cfg.archive, &archive)] {
        if let Some(l) = queue::conflict_marker(body) {
            marked = true;
            say(format!(
                "{name} line {l} holds a git conflict marker — resolve the conflict, then commit"
            ));
        }
    }
    // Stages outlive their markers; look for them only where a conflict is likely,
    // so a clean repository pays no git command for it.
    if (marked || store::mid_operation(repo))
        && let Some(w) = repo.trunk_checkout()?
        && let Err(e) = store::refuse_unmerged(repo, &w)
    {
        say(e);
    }
    let mut cross = false;
    for a in &archived {
        if tasks.iter().any(|t| t.id == a.id) {
            cross = true;
            say(format!(
                "#{} is in both {} and {}",
                a.id, repo.cfg.file, repo.cfg.archive
            ));
        }
    }
    // After a missed first archive the checkout's index lacks the archive too:
    // an ordinary commit there would take it off the trunk.
    // After a later one only the marker a missed commit leaves tells. Read
    // only: a stale marker is noted, and cleared by a write or the hook.
    // Working files alone behind are a note: no index is waiting to be committed.
    let mut behind_note = None;
    match store::behind(repo, true) {
        Some(b) if cross || b.index => say(format!(
            "the trunk checkout missed a commit to {} (a commit there would undo it) — {}",
            repo.trunk, b.remedy
        )),
        Some(b) => {
            behind_note = Some(format!(
                "{}; a commit of it there would undo what it missed — {}",
                b.what, b.remedy
            ))
        }
        None => {}
    }
    // A root `wt new` refuses: every worktree is blocked until it is fixed.
    if let Err(e) = repo.wt_root() {
        say(e);
    }
    let ids: HashSet<u64> = tasks.iter().chain(&archived).map(|t| t.id).collect();
    let cfg = &repo.cfg;
    let mut long = 0;
    for t in &tasks {
        for n in &t.needs {
            if *n == t.id {
                say(format!(
                    "#{} needs itself, so it can never be ready — drop it from needs:",
                    t.id
                ));
            } else if !ids.contains(n) {
                say(format!("#{} needs #{n}, which does not exist", t.id));
            }
        }
        if let Some(f) = t.from
            && f == t.id
        {
            say(format!(
                "#{} is from itself — drop from: or name the task that raised it",
                t.id
            ));
        } else if let Some(f) = t.from
            && !ids.contains(&f)
        {
            say(format!("#{} is from:#{f}, which does not exist", t.id));
        }
        let lane = t.lane.as_deref().unwrap_or(&cfg.default_lane);
        if cfg.lane(lane).is_none() {
            say(format!(
                "#{} is on lane >{lane}, which the config does not name",
                t.id
            ));
        }
        let want = match t.state {
            State::Done => cfg.done_section.clone(),
            _ => cfg.section_for(lane),
        };
        if t.section.as_deref() != Some(want.as_str()) {
            say(format!(
                "#{} ({}) sits under {:?}, expected {:?}",
                t.id,
                t.state.name(),
                t.section.as_deref().unwrap_or("no heading"),
                want
            ));
        }
        if let Some(b) = &t.bad_branch {
            say(format!(
                "#{}'s {}",
                t.id,
                queue::bad_branch_problem(b, t.id, &cfg.cmd_tasks, &cfg.file)
            ));
        }
        if t.state == State::Review {
            match &t.branch {
                None => say(format!("#{} is submitted with no branch", t.id)),
                Some(b) if !git::branch_exists(&repo.primary, b) => say(format!(
                    "#{} is submitted on {b}, which does not exist",
                    t.id
                )),
                _ => {}
            }
        }
        if t.state != State::Done && cfg.title_max > 0 && t.text.chars().count() > cfg.title_max {
            long += 1;
        }
    }
    if queue::unclosed_fence(&text) {
        say("a ``` fence is never closed — every task after it is invisible".into());
    }
    // The review refs are the other half of the queue: one naming no row at all
    // is a review nobody can answer.
    let known: Vec<u64> = ids.iter().copied().collect();
    for id in review::orphans(repo, &known) {
        say(format!(
            "{} names #{id}, which is in neither {} nor {}",
            review::ref_name(id),
            cfg.file,
            cfg.archive
        ));
    }

    let mut notes = Vec::new();
    // A row under review reads `[ ]` in the file: say how many are out, or the
    // queue looks idle while branches wait. `review` names them; a count here
    // costs the same whether three are out or three hundred.
    let out = tasks.iter().filter(|t| t.state == State::Review).count();
    if out > 0 {
        notes.push(format!("{out} out for review — `{} review`", cfg.cmd_tasks));
    }
    // A review the queue has settled: whatever closed the row could not end it.
    // Harmless — nothing overlays a closed row — and ended by a reopen.
    let closed: Vec<u64> = tasks
        .iter()
        .chain(&archived)
        .filter(|t| t.state == State::Done)
        .map(|t| t.id)
        .collect();
    for id in review::live_but_closed(repo, &closed) {
        notes.push(format!(
            "#{id} is closed, but {} never ended — a reopen ends it",
            review::ref_name(id)
        ));
    }
    let open = |id: &u64| tasks.iter().any(|t| t.id == *id && t.state != State::Done);
    for id in review::silent(repo).into_iter().filter(open) {
        notes.push(format!(
            "{} holds no review event, so #{id} reads open — `git log {0}` shows what is on it, and `git update-ref -d {0}` clears it so that the task can be submitted",
            review::ref_name(id)
        ));
    }
    for remote in review::unfetched_remotes(repo) {
        notes.push(format!(
            "{remote} is not fetched for review refs, so submitted work reads open here — {}",
            crate::writable::config_fix(
                repo,
                &format!(
                    "git config --add {} \"+refs/5w/*:refs/5w/*\"",
                    shell_word(&format!("remote.{remote}.fetch"))
                )
            )
        ));
    }
    notes.extend(behind_note);
    if store::marker_left_over(repo) {
        notes.push(format!(
            "a missed-commit marker for {} is left over — any 5w write or `5w lint --staged` clears it",
            repo.trunk
        ));
    }
    let mut closed: Vec<u64> = tasks
        .iter()
        .filter(|t| t.state == State::Done)
        .map(|t| t.id)
        .collect();
    if !closed.is_empty() {
        // One the trunk has archived is for the checkout to settle, not to archive.
        let done = queue::parse(&repo.committed_archive().unwrap_or_default());
        closed.retain(|id| !done.iter().any(|t| t.id == *id));
    }
    let closed = closed.len();
    if closed > 0 {
        notes.push(format!(
            "{closed} closed tasks still in {} — `5w archive` moves them out",
            cfg.file
        ));
    }
    notes.extend(crate::lint::under_committed_rules(repo).1);
    notes.extend(crate::upkeep::notes(repo)?);
    notes.extend(crate::wt::copy_notes(repo));
    notes.extend(crate::wt::stack_notes(repo));
    notes.extend(crate::wt::moved_note(repo));
    notes.extend(crate::git::inner_entry_notes(&repo.wt_root_named().0));
    notes.extend(crate::writable::open_worktree_notes(&repo.common));
    notes.extend(crate::writable::config_lock_note(&repo.common));
    // Nobody is briefed from a server, a bare repository with no worktree.
    if !repo.bare || git::has_linked_worktree(&repo.primary).unwrap_or(false) {
        notes.extend(skipped_doc_notes(&repo.cfg));
        notes.extend(heavy_doc_notes(repo, &tasks));
        notes.extend(missing_context_notes(repo));
        notes.extend(section_notes(repo, &tasks));
    }
    if long > 0 {
        notes.push(format!(
            "{long} open titles over {} chars — `5w split`",
            cfg.title_max
        ));
    }
    Ok(Doctor {
        problems,
        notes,
        queued: tasks.len(),
        archived: archived.len(),
    })
}

// --- writing -------------------------------------------------------------------------------

fn validate_field(repo: &Repo, w: &str, ids: &HashSet<u64>, this: Option<u64>) -> Res<Kind> {
    if w.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("a field cannot contain whitespace or control characters: {w:?}");
    }
    let k = queue::classify(w);
    match k {
        Kind::Area | Kind::Level => {}
        Kind::Text if queue::branch_lookalike(w) => {
            bail!("not a valid branch name: {:?}", &w[7..]);
        }
        Kind::Branch => {
            if !git::is_branch_name(&repo.primary, &w[7..]) {
                bail!("not a valid branch name: {:?}", &w[7..]);
            }
        }
        Kind::Lane => {
            if repo.cfg.lane(&w[1..]).is_none() {
                let names: Vec<String> = repo
                    .cfg
                    .lanes
                    .iter()
                    .map(|l| format!(">{}", l.name))
                    .collect();
                // Named only by the trunk checkout's uncommitted copy: say what makes it one.
                let uncommitted = repo
                    .cfg
                    .checkout_text
                    .as_deref()
                    .and_then(|t| crate::config::Config::from_toml(t).ok())
                    .is_some_and(|c| c.lane(&w[1..]).is_some());
                if uncommitted {
                    bail!(
                        "unknown lane {w}: only the uncommitted {} names it — commit {} on {} first",
                        store::CONFIG_FILE,
                        store::CONFIG_FILE,
                        repo.trunk
                    );
                }
                bail!("unknown lane {w} (have: {})", names.join(" "));
            }
        }
        Kind::Needs => {
            for n in w[6..].split([',', '#']).filter(|s| !s.is_empty()) {
                let n: u64 = n.parse().map_err(|_| format!("bad blocker in {w}"))?;
                if !ids.contains(&n) {
                    bail!("needs #{n}, which does not exist");
                }
                if this == Some(n) {
                    bail!("#{n} cannot need itself — name the task that blocks it");
                }
            }
        }
        Kind::From => {
            let n: u64 = w[6..].parse().map_err(|_| format!("bad id in {w}"))?;
            if !ids.contains(&n) {
                bail!("from #{n}, which does not exist");
            }
            if this == Some(n) {
                bail!(
                    "#{n} cannot be from itself — name the task that raised it, or clear from: with `-`"
                );
            }
        }
        _ => bail!("not a field: {w:?} (want @area !n >lane needs:#a,#b from:#n branch:x)"),
    }
    Ok(k)
}

/// Accept `area:x level:n lane:x` as spellings that survive an unquoted shell.
fn normalise_field(a: &str) -> String {
    if let Some(v) = a.strip_prefix("area:") {
        format!("@{v}")
    } else if let Some(v) = a.strip_prefix("level:") {
        format!("!{v}")
    } else if let Some(v) = a.strip_prefix("lane:") {
        format!(">{v}")
    } else {
        a.to_string()
    }
}

fn add(repo: &Repo, args: &[String]) -> Res<()> {
    let usage =
        "usage: 5w add <text> [@area] [!n] [>lane] [needs:#1,#2] [from:#n] [--body <text>|-]";
    let mut text = None;
    let mut fields = Vec::new();
    let mut body: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--body" {
            let v = args.get(i + 1).ok_or(usage)?;
            body = Some(if v == "-" {
                let mut s = String::new();
                std::io::stdin()
                    .read_to_string(&mut s)
                    .map_err(|e| e.to_string())?;
                s
            } else {
                v.clone()
            });
            i += 2;
            continue;
        }
        if text.is_some() && a.starts_with("--") {
            return Err(unknown_flag(repo, "add", a));
        }
        if text.is_none() {
            if a.starts_with('-') {
                bail!(
                    "text first, not a flag: {a} ({} add --help)",
                    repo.cfg.cmd_tasks
                );
            }
            text = Some(a.clone());
        } else {
            fields.push(normalise_field(a));
        }
        i += 1;
    }
    let mut text = text.ok_or(usage)?;
    if text.contains(['\n', '\r']) {
        bail!("text is one line; the rest goes in --body");
    }
    let q = Q::load(repo)?;
    let ids: HashSet<u64> = q.tasks.iter().chain(&q.archived).map(|t| t.id).collect();
    let mut lane = repo.cfg.default_lane.clone();
    for f in &fields {
        if validate_field(repo, f, &ids, None)? == Kind::Lane {
            lane = f[1..].to_string();
        }
    }
    if let Some(w) = queue::field_word(&text, &[]) {
        bail!(
            "text contains {w:?}, which reads as a field — pass fields as separate arguments, or reword it"
        );
    }
    let mut body_lines = Vec::new();
    if let Some((title, rest)) = queue::split_title(&text, repo.cfg.title_max) {
        // The cut drops punctuation, so `needs:#9;` in prose would end the
        // title as `needs:#9`, a field nobody checked.
        if let Some(w) = queue::field_word(&title, &[]) {
            bail!("splitting the title would leave {w:?}, which reads as a field — reword it");
        }
        println!(
            "  (text over {} chars: the rest went to the body)",
            repo.cfg.title_max
        );
        text = title;
        body_lines = queue::body_lines(&rest, 100);
    }
    body_lines.extend(
        body.map(|b| queue::body_lines(&b, usize::MAX))
            .unwrap_or_default(),
    );
    let section = repo.cfg.section_for(&lane);
    let done = repo.cfg.done_section.clone();
    let minted = std::cell::Cell::new(0);
    let prefix = repo.cfg.commit_prefix.clone();
    let short_text = truncate(&text, 60);
    store::transact(
        repo,
        |ctx| format!("{prefix}: add #{} — {short_text}", ctx.next_id),
        &[],
        |_| Ok(()),
        |f, ctx| {
            let mut line = format!("- [ ] #{} {text}", ctx.next_id);
            for fld in &fields {
                line.push(' ');
                line.push_str(fld);
            }
            let mut block = vec![line];
            block.extend(body_lines.iter().cloned());
            f.queue.insert(block, &section, Some(&done));
            minted.set(ctx.next_id);
            Ok(())
        },
    )?;
    println!("  added #{}", minted.get());
    let area = fields.iter().find_map(|f| f.strip_prefix('@'));
    warn_unresolved(repo, area, &format!("{text} {}", body_lines.join(" ")));
    Ok(())
}

/// A worker's question for the owner: a row on the first decision lane, linked
/// `from:` the task that raised it, the recommendation in the body. Work that
/// waits on the answer says `needs:` the new row.
fn ask(repo: &Repo, args: &[String]) -> Res<()> {
    let usage = "usage: 5w ask <from-id> <text> [--rec <text>]";
    let mut words = Vec::new();
    let mut rec = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--rec" {
            rec = Some(args.get(i + 1).ok_or(usage)?.clone());
            i += 2;
        } else {
            words.push(args[i].as_str());
            i += 1;
        }
    }
    let [from, text] = words[..] else {
        bail!("{usage}");
    };
    let from = parse_id(from)?;
    let Some(lane) = repo
        .cfg
        .lanes
        .iter()
        .find(|l| l.kind == crate::config::LaneKind::Decision)
    else {
        bail!("no decision lane is configured: add a lane of kind decision to the config");
    };
    let mut a = vec![
        text.to_string(),
        format!(">{}", lane.name),
        format!("from:#{from}"),
    ];
    // The question stays in the raising task's area filters.
    let q = Q::load(repo)?;
    if let Some(area) = q
        .tasks
        .iter()
        .chain(&q.archived)
        .find(|t| t.id == from)
        .and_then(|t| t.area.as_ref())
    {
        a.push(format!("@{area}"));
    }
    if let Some(r) = rec {
        a.push("--body".into());
        a.push(format!("Recommendation: {r}"));
    }
    add(repo, &a)
}

fn set(repo: &Repo, args: &[String]) -> Res<()> {
    let usage = "usage: 5w set <id> <area|level|lane|needs|from|branch|body> <value|->, or body --append <text|-> | --clear; - reads stdin for body, clears the others (5w set --help)";
    let id = parse_id(args.first().ok_or(usage)?)?;
    let field = args.get(1).ok_or(usage)?.as_str();
    let value = args.get(2).ok_or(usage)?.as_str();
    // One value per form: a word past it would otherwise be dropped unseen, as
    // an unquoted `--append two words` once kept only `two`. `--clear` takes
    // none, `--append` one text after it.
    let takes = if field == "body" && value == "--append" {
        4
    } else {
        3
    };
    if args.len() > takes {
        bail!("{usage} — quote a value that has spaces");
    }
    let q = Q::load(repo)?;
    let t = q.get(id)?;
    // A closed task's fields are its record; its branch is what ship keys on.
    if t.state == State::Done {
        bail!("#{id} is closed; `{} open {id}` first", repo.cfg.cmd_tasks);
    }
    if field == "body" {
        let edit = match value {
            "--clear" => BodyEdit::Clear,
            "--append" => BodyEdit::Append(args.get(3).ok_or(usage)?),
            v => BodyEdit::Replace(v),
        };
        let long = queue::split_title(&t.text, repo.cfg.title_max).is_some();
        return set_body(repo, id, long, edit, t.area.as_deref());
    }
    let ids: HashSet<u64> = q.tasks.iter().chain(&q.archived).map(|t| t.id).collect();
    let (kind, v) = match field {
        "area" => (Kind::Area, value.trim_start_matches('@').to_string()),
        "level" => (Kind::Level, value.trim_start_matches('!').to_string()),
        "lane" => (Kind::Lane, value.trim_start_matches('>').to_string()),
        "needs" => (Kind::Needs, value.trim_start_matches("needs:").to_string()),
        "from" => {
            let v = value.trim_start_matches("from:").trim_start_matches('#');
            (Kind::From, format!("#{v}"))
        }
        "branch" => (Kind::Branch, value.to_string()),
        _ => bail!("{usage}"),
    };
    let clear = value == "-";
    if !clear {
        let spelled = match kind {
            Kind::Area => format!("@{v}"),
            Kind::Level => format!("!{v}"),
            Kind::Lane => format!(">{v}"),
            Kind::Needs => format!("needs:{v}"),
            Kind::From => format!("from:{v}"),
            _ => format!("branch:{v}"),
        };
        if validate_field(repo, &spelled, &ids, Some(id))? != kind {
            bail!("{value:?} is not a valid {field}");
        }
    }
    let to = (kind == Kind::Lane).then(|| {
        repo.cfg
            .section_for(if clear { &repo.cfg.default_lane } else { &v })
    });
    let msg = format!("{}: set #{id} {field} {value}", repo.cfg.commit_prefix);
    let done = repo.cfg.done_section.clone();
    let tasks_cmd = repo.cfg.cmd_tasks.clone();
    store::transact(
        repo,
        |_| msg.clone(),
        &[id],
        |c| open_only(c, id, &tasks_cmd),
        |f, _| {
            f.queue.update(
                id,
                |l| queue::set_field(l, kind, (!clear).then_some(v.as_str())),
                to.as_deref(),
                Some(&done),
            )
        },
    )
}

fn submit(repo: &Repo, args: &[String]) -> Res<()> {
    let usage =
        "usage: 5w submit <id> [branch] [--agent <name>] [--model <id>] [--param <key>=<value>]...";
    let (args, worker) = worker_flags(repo, "submit", args, true)?;
    if args.len() > 2 {
        bail!("{usage}");
    }
    let id = parse_id(args.first().ok_or(usage)?)?;
    let q = Q::load(repo)?;
    let t = q.get(id)?;
    if t.state == State::Done {
        // Accepted, not landed: what a changed branch needs is a second read.
        if let Some(b) = &t.branch
            && reaccept_allowed(repo, &q, t).is_ok()
        {
            bail!(
                "#{id} is closed: accepted, not landed yet — if {b} changed since, the reviewer reads it again and runs `{} accept {id} --at {}`",
                repo.cfg.cmd_tasks,
                shell_word(b)
            );
        }
        bail!("#{id} is closed");
    }
    let branch = match (args.get(1).copied(), &t.branch) {
        (Some(b), Some(tb)) if b != tb => bail!("#{id} names branch {tb}, not {b}"),
        (Some(b), _) => b.clone(),
        (None, Some(tb)) => tb.clone(),
        (None, None) => match git::current_branch(&repo.cwd) {
            Some(b) if b != repo.trunk => b,
            _ => bail!("name the branch: 5w submit {id} <branch>"),
        },
    };
    if !git::branch_exists(&repo.primary, &branch) {
        bail!("no branch {branch}");
    }
    if let Some(wt) = git::worktree_of(&repo.primary, &branch)? {
        let subs = git::submodules(&wt)?;
        if git::dirty_deep(&wt, &subs)? {
            // In a submodule alone, which a commit here passes over: say where.
            let own = git::dirty(&wt)?;
            let sub = subs
                .iter()
                .filter(|_| !own)
                .find(|s| git::dirty_deep(&wt, std::slice::from_ref(*s)).unwrap_or(true));
            if let Some(s) = sub {
                bail!(
                    "{branch} has uncommitted files in its submodule {} (in {}); clean them there, then submit",
                    s.path,
                    wt.display()
                );
            }
            // The commit a sandboxed worker can make, where it can run.
            let how = match crate::commit::gate("5w commit") {
                Ok(()) => format!(
                    "`{} commit {} -m <msg> --all`",
                    repo.cfg.cmd_tasks,
                    shell_word(&branch)
                ),
                Err(_) => "commit".to_string(),
            };
            bail!(
                "{branch} has uncommitted files in {}; {how}, then submit",
                wt.display()
            );
        }
        if let Some(s) = git::say_placeholders(git::placeholders(&wt)) {
            println!("  {s} in {} passed over", wt.display());
        }
    }
    let tip =
        git::rev(&repo.primary, &format!("refs/heads/{branch}")).ok_or("cannot resolve branch")?;
    submit_at(repo, t, &branch, &tip, &worker)
}

/// Submit `t` as `branch` at `tip`: the event `submit` and `ci --event submit`
/// share. It writes `refs/5w/review/<id>`, not a queue commit — the trunk keeps
/// the row `[ ]` until it closes (`review::overlay`). `worker` is who did it; at
/// the commit already submitted it corrects what that submit says, and only then
/// does an earlier submit's stand: a new tip may be someone else's.
pub fn submit_at(
    repo: &Repo,
    t: &Task,
    branch: &str,
    tip: &str,
    worker: &review::Worker,
) -> Res<()> {
    let id = t.id;
    if !crate::config::is_branch_name(branch) {
        bail!(
            "not a valid branch name: {branch:?}; rename the branch (`git branch -m -- <old> <new>`), then submit"
        );
    }
    if let Some(fix) = repo.origin_only_fix() {
        bail!("{fix}");
    }
    let branch = branch.to_string();
    let ahead = git::count(&repo.primary, &format!("refs/heads/{}..{tip}", repo.trunk))?;
    if ahead == "0" {
        eprintln!("warning: {branch} has nothing {} lacks", repo.trunk);
    }
    if let Some(base) = git::merge_base_opt(&repo.primary, &repo.trunk, tip) {
        let bad = crate::lint::local_links(repo, &base, tip)?;
        if !bad.is_empty() {
            bail!("{}", crate::lint::local_links_refusal(&bad));
        }
    }
    warn_not_delegable(repo, t, "submit it");
    // The row's own branch: field still binds, as it did when submit committed.
    if let Some(b) = &t.branch
        && *b != branch
    {
        bail!("#{id} names branch {b}, not {branch}");
    }
    // Its own review's last commit is no work, and submitted would read as the
    // one the review opened on: every round below it would be lost.
    if [review::ref_name(id), review::log_ref_name(id)]
        .iter()
        .any(|r| git::rev(&repo.primary, r).as_deref() == Some(tip))
    {
        bail!(
            "{branch} is at #{id}'s review ref, not at work of its own; put it back on your commits (`git branch -f {} <commit>`), then submit",
            shell_word(&branch)
        );
    }
    let prev = review::last(repo, id);
    let mut worker = worker.clone();
    if let Some(p) = &prev
        && p.kind == review::Kind::Submit
        && p.at.as_deref() == Some(tip)
    {
        worker = p.worker.corrected(&worker);
        if worker == p.worker {
            // The same commit again, only to say which session submits it.
            if crate::rule::unrecorded(repo, id, tip) {
                crate::rule::submitted(repo, id, tip);
                println!(
                    "  #{id} already submitted at {}; session recorded",
                    short(tip)
                );
                return Ok(());
            }
            bail!("#{id} is already submitted at {}", short(tip));
        }
        params_fit(&worker)?;
    }
    // The full sha: a prefix is ambiguous once another object shares it, and could
    // name a different commit than the one submitted.
    let sha = tip.to_string();
    review::record(
        repo,
        &review::Event {
            kind: review::Kind::Submit,
            id,
            branch: Some(branch.clone()),
            at: Some(sha.clone()),
            worker: worker.clone(),
            rework: None,
            time: 0,
            commit: String::new(),
        },
        prev.as_ref(),
    )?;
    crate::rule::submitted(repo, id, &sha);
    println!(
        "  #{id} submitted — {branch} at {}{}",
        short(&sha),
        dotted(&worker)
    );
    if let Some(h) = review::push_hint(repo, id) {
        println!("{h}");
    }
    Ok(())
}

/// ` · agent:… · model:… · key=value`, for the end of a line.
fn dotted(w: &review::Worker) -> String {
    w.facts().iter().map(|f| format!(" · {f}")).collect()
}

fn review(repo: &Repo, args: &[String]) -> Res<()> {
    let o = opts(args)?;
    let q = Q::load(repo)?;
    let mut found = None;
    // Tasks whose submitted: names no one commit: a plain accept refuses them.
    let mut unclear = Vec::new();
    for t in q.tasks.iter().filter(|t| t.state == State::Review) {
        found = found.or(Some((t.id, t.branch.clone())));
        if o.ids {
            println!("{}", t.id);
            continue;
        }
        let mut notes = Vec::new();
        let b = t.branch.as_deref();
        let tip = b.and_then(|b| git::rev(&repo.primary, &format!("refs/heads/{b}")));
        if b.is_some() && tip.is_none() {
            notes.push("branch is gone".to_string());
        }
        let mut moved = None;
        if let (Some(tip), Some(sub)) = (&tip, &t.submitted) {
            match git::recorded(&repo.primary, sub) {
                git::Recorded::Commit(c) if c == *tip => moved = Some("0".to_string()),
                git::Recorded::Commit(c) => {
                    let n = git::count_opt(&repo.primary, &format!("{c}..{tip}"));
                    notes.push(format!(
                        "moved since submit (+{} commits)",
                        n.as_deref().unwrap_or("?")
                    ));
                    moved = n;
                }
                git::Recorded::Ambiguous => {
                    unclear.push(t.id);
                    notes.push(format!("submitted:{sub} is ambiguous"))
                }
                git::Recorded::Invalid => {
                    unclear.push(t.id);
                    notes.push(format!("submitted:{sub} is not a sha"))
                }
                git::Recorded::Missing => notes.push(format!("submitted:{sub} is gone")),
            }
        }
        let (mut stat, mut behind) = (None, None);
        if let (Some(b), Some(_)) = (b, &tip) {
            let range = format!("{}...{b}", repo.trunk);
            stat = git::shortstat(&repo.primary, &range);
            behind = git::count_opt(&repo.primary, &format!("{b}..{}", repo.trunk));
        }
        if o.json {
            let num = |v: &Option<String>| v.clone().unwrap_or("null".into());
            let j = q.json(t, o.full, true);
            println!(
                "{}{},\"tip\":{},\"moved\":{},\"diff\":{},\"behind\":{}}}",
                &j[..j.len() - 1],
                // The short row carries no field beyond the list's.
                if o.full {
                    String::new()
                } else {
                    q.worker_json(t)
                },
                tip.as_deref().map(js).unwrap_or("null".into()),
                num(&moved),
                stat.as_deref()
                    .map(|s| js(s.trim()))
                    .unwrap_or("null".into()),
                num(&behind),
            );
            continue;
        }
        q.row(t, &notes.join(", "), &o);
        if let (Some(b), Some(_)) = (b, &tip) {
            let range = format!("{}...{b}", repo.trunk);
            let behind = match behind.as_deref() {
                Some(n) if n != "0" && !n.is_empty() => format!(" · {n} behind"),
                _ => String::new(),
            };
            println!(
                "    {} · git diff {}{behind}{}",
                stat.as_deref().unwrap_or_default().trim(),
                shell_word(&range),
                dotted(&q.worker(t))
            );
        } else {
            let who = q.worker(t).facts();
            if !who.is_empty() {
                println!("    {}", who.join(" · "));
            }
        }
    }
    if o.json || o.ids {
        return Ok(());
    }
    match &found {
        Some((id, _)) if unclear.contains(id) => println!(
            "→ once #{id} is reviewed: {} accept {id} --at <the commit you reviewed>",
            repo.cfg.cmd_tasks
        ),
        // Ship is the one step: it verifies, lands and closes the row.
        Some((_, Some(b))) => println!("→ {} {}", repo.cfg.cmd_ship, shell_word(b)),
        Some((id, None)) => println!("→ {} accept {id}", repo.cfg.cmd_tasks),
        None => println!("(nothing submitted)"),
    }
    let checklist = &repo.cfg.checklist;
    if !checklist.is_empty() {
        if o.flags.iter().any(|f| f == "--checklist") || (!o.compact && found.is_some()) {
            println!("checklist:");
            for (i, c) in checklist.iter().enumerate() {
                print!("  {}. {c}\n", i + 1);
            }
        } else if found.is_some() {
            println!("(checklist: 5w review --checklist)");
        }
    }
    Ok(())
}

fn accept(repo: &Repo, args: &[String]) -> Res<()> {
    if args.iter().any(|a| a == "--by-rule") {
        return crate::rule::accept(repo, args);
    }
    let usage = "usage: 5w accept <id>... [--at <rev>] [--force] | --by-rule <id> [--dry-run]";
    let mut ids = Vec::new();
    let mut at = None;
    let mut force = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--at" => {
                at = Some(args.get(i + 1).ok_or(usage)?.clone());
                i += 1;
            }
            "--force" => force = true,
            a if a.starts_with("--") => return Err(unknown_flag(repo, "accept", a)),
            a => ids.push(parse_id(a)?),
        }
        i += 1;
    }
    if ids.is_empty() {
        bail!("{usage}");
    }
    if at.is_some() && ids.len() > 1 {
        bail!("--at names one reviewed commit: accept one id with it");
    }
    if let Some(d) = ids
        .iter()
        .enumerate()
        .find_map(|(n, id)| ids[..n].contains(id).then_some(id))
    {
        bail!("#{d} is named twice — a commit edits a row once");
    }
    // Every id is checked as it would be alone, and the round is one commit, as
    // `batch` makes one: its subject names each row, its body holds each edit's
    // own message. All or nothing — a refusal at the third id must not leave the
    // first two accepted, since the round was read as a whole.
    if ids.len() > 1 && !store::batching() {
        return store::batch(repo, || {
            for &id in &ids {
                accept_one(repo, id, at.as_deref(), force, None, false, None)
                    .map(|_| ())
                    .map_err(|e| format!("{e}; nothing accepted"))?;
            }
            Ok(())
        });
    }
    for &id in &ids {
        accept_one(repo, id, at.as_deref(), force, None, false, None)?;
    }
    Ok(())
}

/// Whether `t`, a closed row, may be re-accepted: closed via:review, still in
/// the queue file, and its branch still there with neither the reviewed commit
/// nor the branch's tip on the trunk — a change not landed yet.
fn reaccept_allowed(repo: &Repo, q: &Q, t: &Task) -> Res<()> {
    let id = t.id;
    let p = &repo.primary;
    let trunk = &repo.trunk;
    if t.via.as_deref() != Some("review") {
        bail!(
            "#{id} closed via:{}, not via:review — nothing to re-accept",
            t.via.as_deref().unwrap_or("?")
        );
    }
    if q.is_archived(id) {
        bail!("#{id} is archived: its change landed — nothing to re-accept");
    }
    let Some(b) = t.branch.as_deref() else {
        bail!("#{id} names no branch — nothing to re-accept");
    };
    let Some(tip) = git::rev(p, &format!("refs/heads/{b}")) else {
        bail!("#{id}'s branch {b} is gone: its change landed — nothing to re-accept");
    };
    let reviewed = match t.reviewed.as_deref().map(|r| git::recorded(p, r)) {
        Some(git::Recorded::Commit(c)) => Some(c),
        _ => None,
    };
    if git::is_ancestor(p, &tip, trunk) || reviewed.is_some_and(|r| git::is_ancestor(p, &r, trunk))
    {
        bail!("#{id}'s change is on {trunk}: it landed — nothing to re-accept");
    }
    Ok(())
}

/// Accept #`id`. With `fold`, the queue edit is computed and returned instead
/// of committed: `ship --squash` puts it in the landing commit's tree, so the
/// landing and the close are one commit (#136). Everything judged before the
/// write — the reviewed commit, the guards, the review ref — is judged the same
/// either way.
pub fn accept_one(
    repo: &Repo,
    id: u64,
    at: Option<&str>,
    force: bool,
    trailer: Option<&str>,
    fold: bool,
    by: Option<&str>,
) -> Res<Option<(String, String)>> {
    let tasks = &repo.cfg.cmd_tasks;
    let q = Q::load(repo)?;
    let t = q.get(id)?;
    // A re-accept: a row accepted via:review whose branch has not landed, read
    // again at `--at` after it changed (a rebase that moved its context). Only
    // `reviewed:` and `submitted:` move; the row stays closed.
    let reaccept = t.state == State::Done && at.is_some() && !fold;
    if reaccept {
        reaccept_allowed(repo, &q, t)?;
    }
    match t.state {
        State::Done if reaccept => {}
        State::Done => bail!("#{id} is already closed"),
        State::Open if !force => {
            bail!(
                "#{id} was never submitted — worker: `{tasks} submit {id} <branch>`; self-done: `{tasks} done {id} --self`"
            )
        }
        _ => {}
    }
    warn_not_delegable(repo, t, "accept it");
    let mut reviewed = None;
    if let Some(b) = &t.branch {
        let tip = git::rev(&repo.primary, &format!("refs/heads/{b}"));
        match (at, tip) {
            (Some(r), _) => {
                reviewed =
                    Some(git::rev(&repo.primary, r).ok_or_else(|| format!("cannot resolve {r}"))?)
            }
            (None, Some(tip)) => {
                // The review was of the submitted commit; later ones are unread.
                // A rebase whose diff is the same change (`git::change_id`, as
                // ship compares it) was read, and is recorded at its new tip.
                if let Some(sub) = &t.submitted
                    && !force
                {
                    let p = &repo.primary;
                    let trunk = &repo.trunk;
                    let n = match git::recorded(p, sub) {
                        git::Recorded::Commit(c) if c == tip => None,
                        git::Recorded::Commit(c)
                            if git::change_id(p, trunk, &c).ok()
                                == git::change_id(p, trunk, &tip).ok() =>
                        {
                            None
                        }
                        git::Recorded::Commit(c) if !git::is_ancestor(p, &c, &tip) => bail!(
                            "{b} is not the change submitted at {} (`git range-diff {} {}`); once read, `{tasks} accept {id} --at {}`",
                            short(sub),
                            shell_word(&format!("{trunk}...{sub}")),
                            shell_word(&format!("{trunk}...{b}")),
                            shell_word(b)
                        ),
                        git::Recorded::Commit(c) => Some(
                            git::count_opt(&repo.primary, &format!("{c}..{tip}"))
                                .unwrap_or("?".into()),
                        ),
                        git::Recorded::Missing => Some("?".into()),
                        git::Recorded::Ambiguous => bail!(
                            "#{id}'s submitted:{sub} is ambiguous: more than one commit starts with it; once {b} is reviewed, `{tasks} accept {id} --at {}`",
                            short(&tip)
                        ),
                        git::Recorded::Invalid => bail!(
                            "#{id}'s submitted:{sub} is not a commit name (7 or more hex digits); once {b} is reviewed, `{tasks} accept {id} --at {}`",
                            short(&tip)
                        ),
                    };
                    if let Some(n) = n {
                        bail!(
                            "{b} gained {n} commit(s) after it was submitted at {}: `git log {}`; once reviewed, `{tasks} accept {id} --at {}`",
                            short(sub),
                            shell_word(&format!("{sub}..{b}")),
                            short(&tip)
                        );
                    }
                }
                reviewed = Some(tip);
            }
            (None, None) if force => {
                eprintln!("warning: branch {b} is gone; no reviewed commit recorded")
            }
            (None, None) => bail!(
                "branch {b} is gone, so there is nothing to record as reviewed (--force if it landed another way)"
            ),
        }
    }
    let sha = reviewed.clone();
    // `ship` closes a task in the commit that records its landing: one commit,
    // the accept edit with the range and change id it covers in its body.
    let msg = match trailer {
        Some(t) => format!("{}: accept #{id}\n\n{t}", repo.cfg.commit_prefix),
        None => format!("{}: accept #{id}", repo.cfg.commit_prefix),
    };
    let done = repo.cfg.done_section.clone();
    // The row on the trunk, and the review ref beside it: the file says whether
    // the task is still open, the ref says whether it is under review, and an
    // accept has to find both as it read them.
    let prev = review::last(repo, id);
    // The row as the file has it, without the refs over it: the guard compares
    // like with like, and the ref's own tip says whether the review moved on.
    let filed = |t: &Task| (t.state, t.branch.clone(), t.via.clone());
    let seen = queue::parse(&repo.committed()?.unwrap_or_default())
        .iter()
        .find(|f| f.id == id)
        .map(filed);
    let at = prev.as_ref().map(|p| p.commit.clone());
    let sub = t.submitted.clone();
    let branch = t.branch.clone();
    let guard = |c: Option<&Task>| -> Res<()> {
        let c = committed(c, id)?;
        if seen.is_some()
            && (Some(filed(c)), review::last(repo, id).map(|p| p.commit))
                != (seen.clone(), at.clone())
        {
            bail!("#{id} differs on the trunk from what you read — look again");
        }
        if c.state == State::Done && !reaccept {
            bail!("#{id} is already closed");
        }
        if reaccept {
            return Ok(());
        }
        // Submitted is what the trunk's row or the task's review ref says —
        // never a working copy someone marked `[~]` by hand.
        let submitted = c.state == State::Review
            || review::last(repo, id).is_some_and(|e| e.kind == review::Kind::Submit);
        if !submitted && !force {
            bail!(
                "#{id} is not submitted: neither {} on {} nor {} says so",
                repo.cfg.file,
                repo.trunk,
                review::ref_name(id)
            );
        }
        Ok(())
    };
    let op = |f: &mut store::Files, _: &store::Ctx| -> Res<()> {
        if reaccept {
            return f.queue.update(
                id,
                |l| {
                    let l = queue::set_field(l, Kind::Submitted, sha.as_deref());
                    queue::set_field(&l, Kind::Reviewed, sha.as_deref())
                },
                None,
                None,
            );
        }
        f.queue.update(
            id,
            |l| {
                let l = queue::set_mark(l, State::Done);
                let l = queue::set_field(&l, Kind::Rework, None);
                let l = queue::set_field(&l, Kind::Via, Some("review"));
                let l = queue::set_field(&l, Kind::By, by);
                // The close is where the review lands in the file: the ref
                // carried `submitted:` while the row was `[ ]`.
                let l = queue::set_field(&l, Kind::Submitted, sub.as_deref());
                let l = queue::set_field(&l, Kind::Branch, branch.as_deref());
                queue::set_field(&l, Kind::Reviewed, sha.as_deref())
            },
            Some(&done),
            None,
        )
    };
    // Folding: the caller is `ship --squash`, which puts this edit in the
    // landing commit's own tree rather than in a commit after it (#136). The
    // row is not closed here, so the review ref is not ended here either — the
    // caller does both once the landing is on the trunk.
    if fold {
        return store::preview(repo, &[id], guard, op).map(Some);
    }
    store::transact(repo, |_| msg.clone(), &[id], guard, op)?;
    // The row is the record from here: the review it closes is over.
    end_review(repo, id);
    println!(
        "  #{id} {}accepted{}",
        if reaccept { "re-" } else { "" },
        sha.map(|s| format!(" at {}", short(&s)))
            .unwrap_or_default()
    );
    Ok(None)
}

/// What `5w set <id> body` does to the body.
enum BodyEdit<'a> {
    /// `<text|->`: rewrite it whole.
    Replace(&'a str),
    /// `--append <text|->`: add lines after it, with no read of it first.
    Append(&'a str),
    /// `--clear`: leave the row with none.
    Clear,
}

/// `5w set <id> body <text|->`: the body, rewritten whole. `-` reads stdin, as
/// `add --body` does, so a brief written into a file lands without quoting.
/// `--append` adds to it; `--clear` empties it. An empty or blank text is
/// refused rather than read as a clear: it is what a failed read upstream hands
/// over, and taking it would wipe the body that read was for.
fn set_body(repo: &Repo, id: u64, long_title: bool, edit: BodyEdit, area: Option<&str>) -> Res<()> {
    let tasks = repo.cfg.cmd_tasks.clone();
    // `split` owns where a title ends: while one is still over-long its
    // remainder belongs at the top of the body, and rewriting the body first
    // would have split prepend that remainder to the text which replaced it.
    if long_title {
        bail!(
            "#{id}'s title is over {} characters, so part of it belongs in the body — `{tasks} split` moves it there first, then set it",
            repo.cfg.title_max
        );
    }
    let (value, append) = match edit {
        BodyEdit::Replace(v) => (Some(v), false),
        BodyEdit::Append(v) => (Some(v), true),
        BodyEdit::Clear => (None, false),
    };
    let text = match value {
        Some("-") => {
            let mut s = String::new();
            std::io::stdin()
                .read_to_string(&mut s)
                .map_err(|e| e.to_string())?;
            s
        }
        Some(v) => v.to_string(),
        None => String::new(),
    };
    if value.is_some() && text.trim().is_empty() {
        bail!(
            "an empty body is refused — give it text, or clear it with `{tasks} set {id} body --clear`"
        );
    }
    // Lines inside a fence are never rows: one opened here would hide every row
    // below it from the parser, and from lint.
    if text.lines().any(|l| l.trim_start().starts_with("```")) {
        bail!("a body line cannot open a ``` fence: rows below it would stop being rows");
    }
    let body = queue::body_lines(&text, usize::MAX);
    let n = body.len();
    let lines = |n: usize| format!("{n} line{}", if n == 1 { "" } else { "s" });
    let what = if append {
        format!("+{}", lines(n))
    } else {
        lines(n)
    };
    let msg = format!("{}: set #{id} body ({what})", repo.cfg.commit_prefix);
    store::transact(
        repo,
        |_| msg.clone(),
        &[id],
        |c| open_only(c, id, &tasks),
        |f, _| {
            if append {
                f.queue.append_body(id, &body)
            } else {
                f.queue.set_body(id, &body)
            }
        },
    )?;
    println!("  #{id} body: {what}");
    warn_unresolved(repo, area, &body.join(" "));
    Ok(())
}

fn reject(repo: &Repo, args: &[String]) -> Res<()> {
    let usage = "usage: 5w reject <id> <reason...>";
    let id = parse_id(args.first().ok_or(usage)?)?;
    let reason = args[1..].join(" ");
    if reason.trim().is_empty() {
        bail!("a rejection needs a reason — the next attempt reads it first");
    }
    let tasks = &repo.cfg.cmd_tasks;
    let q = Q::load(repo)?;
    match q.get(id)?.state {
        State::Done => bail!(
            "#{id} is closed, not pending review, so there is nothing to reject — to redo it: `{tasks} open {id}`, then the worker submits"
        ),
        State::Open => bail!(
            "#{id} was never submitted, so there is nothing to reject — worker: `{tasks} submit {id} <branch>`"
        ),
        State::Review => {}
    }
    // First, and a refusal if it fails: a rejection the grant's records miss
    // would leave the commit free to land by rule once submitted again.
    if let Some(at) = q.get(id)?.submitted.as_deref() {
        crate::rule::rejected(repo, id, at)?;
    }
    // A verdict is a review event, not a queue commit: the row never left `[ ]`.
    let prev = review::last(repo, id);
    let branch = prev.as_ref().and_then(|p| p.branch.clone());
    review::record(
        repo,
        &review::Event {
            kind: review::Kind::Reject,
            id,
            branch,
            at: None,
            worker: review::Worker::default(),
            rework: Some(reason.trim().to_string()),
            time: 0,
            commit: String::new(),
        },
        prev.as_ref(),
    )?;
    println!("  #{id} sent back");
    if let Some(h) = review::push_hint(repo, id) {
        println!("{h}");
    }
    Ok(())
}

fn done(repo: &Repo, args: &[String]) -> Res<()> {
    let id = parse_id(
        args.first()
            .ok_or("usage: 5w done <id> --<close> [answer]")?,
    )?;
    let flag = args.get(1).map(|s| s.as_str()).unwrap_or("");
    let rules = &repo.cfg;
    // The flags `done` takes are the lanes' close words, from the config.
    if let Some(extra) = args.get(2)
        && extra.starts_with("--")
        && !rules.lanes.iter().any(|l| extra[2..] == l.close)
    {
        return Err(unknown_flag(repo, "done", extra));
    }
    let q = Q::load(repo)?;
    let t = q.get(id)?;
    if t.state == State::Done {
        bail!("#{id} is already closed");
    }
    let lane_name = t.lane.clone().unwrap_or(rules.default_lane.clone());
    let Some(lane) = rules.lane(&lane_name) else {
        bail!("#{id} is on unknown lane >{lane_name}")
    };
    let decides = lane.kind == crate::config::LaneKind::Decision;
    let want = format!("--{}", lane.close);
    let usage = if decides {
        format!("{want} <answer>")
    } else {
        want.clone()
    };
    if flag != want {
        let tasks = &repo.cfg.cmd_tasks;
        let review = if lane.delegable {
            format!("; delegated work: `{tasks} submit {id}` then `accept`")
        } else {
            String::new()
        };
        bail!(
            "#{id} is >{lane_name}: close with `{tasks} done {id} {usage}` (records via:{}){review}",
            lane.close
        );
    }
    let answer = args[2..].join(" ");
    let answer = answer.trim();
    if decides && answer.is_empty() {
        bail!(
            "#{id} is a decision: record it with `{} done {id} {usage}`",
            repo.cfg.cmd_tasks
        );
    }
    if !decides && args.len() > 2 {
        bail!(
            "done takes one close flag: `{} done {id} {want}`",
            repo.cfg.cmd_tasks
        );
    }
    let answer = decides.then(|| answer.to_string());
    if t.state == State::Review {
        eprintln!(
            "warning: #{id} was submitted; closing via:{} instead of review",
            lane.close
        );
    }
    let close = lane.close.clone();
    let msg = format!("{}: close #{id} via:{close}", repo.cfg.commit_prefix);
    let done = repo.cfg.done_section.clone();
    let tasks_cmd = repo.cfg.cmd_tasks.clone();
    let default_lane = rules.default_lane.clone();
    store::transact(
        repo,
        |_| msg.clone(),
        &[id],
        |c| {
            open_only(c, id, &tasks_cmd)?;
            let l = committed(c, id)?
                .lane
                .clone()
                .unwrap_or(default_lane.clone());
            if l != lane_name {
                bail!("#{id} is >{l} on the trunk, not >{lane_name} — look again");
            }
            Ok(())
        },
        |f, _| {
            f.queue.update(
                id,
                |l| {
                    let l = queue::set_mark(l, State::Done);
                    let l = queue::set_field(&l, Kind::Rework, None);
                    let l = queue::set_field(&l, Kind::Via, Some(&close));
                    queue::set_field(&l, Kind::Answer, answer.as_deref())
                },
                Some(&done),
                None,
            )
        },
    )?;
    end_review(repo, id);
    println!("  #{id} closed via:{close}");
    Ok(())
}

fn reopen(repo: &Repo, id: &str) -> Res<()> {
    let id = parse_id(id)?;
    let q = Q::load(repo)?;
    let t = q.get(id)?;
    if q.is_archived(id) {
        return Err(store::archived(repo, id));
    }
    let section = repo.cfg.section_for(q.lane(t));
    let msg = format!("{}: reopen #{id}", repo.cfg.commit_prefix);
    let done = repo.cfg.done_section.clone();
    store::transact(
        repo,
        |_| msg.clone(),
        &[id],
        |c| committed(c, id).map(|_| ()),
        |f, _| {
            f.queue.update(
                id,
                |l| {
                    let l = queue::set_mark(l, State::Open);
                    let l = queue::set_field(&l, Kind::Via, None);
                    let l = queue::set_field(&l, Kind::By, None);
                    let l = queue::set_field(&l, Kind::Answer, None);
                    let l = queue::set_field(&l, Kind::Reviewed, None);
                    queue::set_field(&l, Kind::Submitted, None)
                },
                Some(&section),
                Some(&done),
            )
        },
    )?;
    // A row taken back is open, and stays open: without this the review it was
    // closed on would be overlaid straight back over it.
    end_review(repo, id);
    println!("  #{id} reopened");
    Ok(())
}

pub const ARCHIVE_HEADER: &str = "# Archive\n\nClosed tasks moved out of the queue by `5w archive`. Their ids stay taken, they still\nsatisfy `needs:`, and ship still reads their `branch:` and `reviewed:`.\n";

/// Move every closed task out of the queue, in one commit touching both files.
/// Only rows closed on the trunk are committed and counted; a row closed only in
/// the checkout moves there, and with none closed on the trunk nothing is committed.
/// A row closed on the trunk that the checkout shows open (reopened by hand, in
/// the working or the staged copy) is not archived anywhere, and a note names it.
/// Nor is a closed row whose id that copy's archive has already, as in a checkout
/// that reworded it and missed its archiving: moved, it would be there twice.
fn archive(repo: &Repo) -> Res<()> {
    let q = Q::load(repo)?;
    let closed = |t: &Task| t.state == State::Done;
    if !q.tasks.iter().any(closed)
        && !queue::parse(&repo.committed()?.unwrap_or_default())
            .iter()
            .any(closed)
    {
        println!("  nothing closed to archive");
        return Ok(());
    }
    let staged = match repo.trunk_checkout()? {
        Some(w) => git::staged(&w, &repo.cfg.file),
        None => None,
    };
    let open: HashSet<u64> = q
        .tasks
        .iter()
        .cloned()
        .chain(queue::parse(staged.as_deref().unwrap_or_default()))
        .filter(|t| !closed(t))
        .map(|t| t.id)
        .collect();
    // Worked out where the op first runs, on the committed copy under the lock:
    // a row closed on the trunk after any earlier read is still counted, and the
    // rows skipped there are skipped in every copy, and only those.
    let skipped: std::cell::RefCell<Option<Vec<u64>>> = std::cell::RefCell::new(None);
    let twice: std::cell::RefCell<std::collections::BTreeSet<u64>> = Default::default();
    let moved = std::cell::Cell::new(None);
    let trunk_moved: std::cell::RefCell<Vec<Vec<String>>> = std::cell::RefCell::new(Vec::new());
    let done = repo.cfg.done_section.clone();
    store::transact(
        repo,
        |_| {
            format!(
                "{}: archive {} closed tasks",
                repo.cfg.commit_prefix,
                moved.get().unwrap_or(0)
            )
        },
        &[],
        |_| Ok(()),
        |f, _| {
            let skip = skipped
                .borrow_mut()
                .get_or_insert_with(|| {
                    queue::parse(&f.queue.text())
                        .iter()
                        .filter(|t| closed(t) && open.contains(&t.id))
                        .map(|t| t.id)
                        .collect()
                })
                .clone();
            let has: Vec<u64> = queue::parse(&f.queue.text())
                .iter()
                .filter(|t| closed(t) && f.archive.block(t.id).is_some())
                .map(|t| t.id)
                .collect();
            let mut blocks = f
                .queue
                .take(|t| closed(t) && !skip.contains(&t.id) && !has.contains(&t.id));
            twice.borrow_mut().extend(has);
            let id = |b: &[String]| b.first().and_then(|l| queue::head(l)).map(|h| h.1);
            match moved.get() {
                None => {
                    moved.set(Some(blocks.len()));
                    *trunk_moved.borrow_mut() = blocks.clone();
                }
                // A row the trunk archives that this copy lacks in both files
                // (deleted from the queue by hand) lands in its archive as the
                // trunk has it: without it, the checkout would delete the row.
                // It goes where the trunk has it among the rows this copy moves.
                Some(_) => {
                    let trunk = trunk_moved.borrow();
                    let rank = |b: &[String]| trunk.iter().position(|t| id(t) == id(b));
                    for (k, b) in trunk.iter().enumerate() {
                        let lacks = |d: &queue::Doc| id(b).is_some_and(|i| d.block(i).is_none());
                        if lacks(&f.queue)
                            && lacks(&f.archive)
                            && !blocks.iter().any(|m| id(m) == id(b))
                        {
                            let at = blocks
                                .iter()
                                .position(|m| rank(m).is_some_and(|r| r > k))
                                .unwrap_or(blocks.len());
                            blocks.insert(at, b.clone());
                        }
                    }
                }
            }
            if !blocks.is_empty() && f.archive.lines.iter().all(|l| l.trim().is_empty()) {
                f.archive = queue::Doc::new(ARCHIVE_HEADER);
            }
            for b in blocks {
                f.archive.insert(b, &done, None);
            }
            Ok(())
        },
    )?;
    let (n, skipped) = (
        moved.get().unwrap_or(0),
        skipped.into_inner().unwrap_or_default(),
    );
    let (trunk, cmd) = (&repo.trunk, &repo.cfg.cmd_tasks);
    match skipped.as_slice() {
        [] => {}
        [id] => println!(
            "  note: #{id} is closed on {trunk} but open in the checkout; not archived — `{cmd} reopen {id}` reopens it on {trunk}, or restore the checkout's row"
        ),
        ids => println!(
            "  note: {} are closed on {trunk} but open in the checkout; not archived — `{cmd} reopen <id>` reopens them on {trunk}, or restore the checkout's rows",
            ids.iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
    let twice = twice.into_inner();
    if let Some(w) = repo.trunk_checkout()?.filter(|_| !twice.is_empty()) {
        let here = queue::parse(&repo.load()?);
        let (files, staged): (Vec<u64>, Vec<u64>) = twice
            .into_iter()
            .partition(|id| here.iter().any(|t| t.id == *id));
        for (ids, whose, cached) in [(files, "checkout's", false), (staged, "staged", true)] {
            if !ids.is_empty() {
                println!(
                    "  note: {} already in {} and still closed in the {whose} {}; not archived again — {}",
                    store::rows(&ids),
                    repo.cfg.archive,
                    repo.cfg.file,
                    store::settle(repo, &w, &ids, cached)
                );
            }
        }
    }
    match n {
        0 => println!("  nothing closed on {trunk} to archive"),
        n => println!("  archived {n} → {}", repo.cfg.archive),
    }
    Ok(())
}

/// Shorten over-long titles into title + body, in one commit: every one of them
/// or, when an open row's title cannot be split without making a field of its prose,
/// none. A closed row of which that is true is named and left as it is.
fn split(repo: &Repo, args: &[String]) -> Res<()> {
    let all = args.iter().any(|a| a == "--all");
    let max = repo.cfg.title_max;
    if max == 0 {
        bail!("title_max is 0 in the config — nothing to split to");
    }
    let q = Q::load(repo)?;
    let ids: Vec<u64> = q
        .tasks
        .iter()
        .filter(|t| (all || t.state != State::Done) && t.text.chars().count() > max)
        .map(|t| t.id)
        .collect();
    // A closed row is not reworded, so one whose cut would read as a field is left
    // long and named; it keeps no other row from being split.
    let mut trial = queue::Doc::new(&repo.load()?);
    let (mut left, mut ids) = (Vec::new(), ids);
    ids.retain(|&id| {
        let closed = q.tasks.iter().any(|t| t.id == id && t.state == State::Done);
        if !closed || trial.block(id).is_none() {
            return true;
        }
        let why = |_: State, w: &str| {
            format!("#{id} is closed and stays long: split, its title would hold {w:?}, which reads as a field")
        };
        trial.split_title(id, max, why).map_err(|e| left.push(e)).is_ok()
    });
    for l in &left {
        println!("  {l}");
    }
    if ids.is_empty() {
        let other = if left.is_empty() { "" } else { "other " };
        println!("  no {other}titles over {max} chars");
        return Ok(());
    }
    let msg = format!(
        "{}: split {} over-long titles",
        repo.cfg.commit_prefix,
        ids.len()
    );
    store::transact(
        repo,
        |_| msg.clone(),
        &[],
        |_| Ok(()),
        |f, _| {
            for &id in &ids {
                // A copy that lacks the task (not yet committed) is left alone.
                if f.queue.block(id).is_some() {
                    f.queue.split_title(id, max, |state, w| {
                        // A closed row is not reworded: opening it again would
                        // drop how it was closed.
                        let fix = match state {
                            State::Done => format!(
                                "it is closed, so leave it: `{} split` without --all",
                                repo.cfg.cmd_tasks
                            ),
                            _ => format!("reword it in {} and commit", repo.cfg.file),
                        };
                        format!(
                            "splitting #{id} would leave {w:?} in its title, which reads as a field — {fix}; nothing split"
                        )
                    })?;
                }
            }
            Ok(())
        },
    )?;
    println!("  split {} titles", ids.len());
    Ok(())
}

/// The write commands `batch` takes: the ones that edit named rows. `submit`
/// and `reject` are not among them — they write `refs/5w/review/<id>` and
/// commit nothing, so a batch would have nothing to hold and could not take
/// them back when a later line refuses.
const BATCH_COMMANDS: &[&str] = &["add", "set", "accept", "done", "open", "reopen"];

/// Several queue edits in one commit — one signature for a round of review.
/// Each stdin line is a write command as it would follow `5w`; each runs with
/// every check it has alone, under one lock held for the whole batch and
/// against the queue as the trunk and the lines before it leave it. The first
/// refusal ends the batch with nothing committed.
fn batch(repo: &Repo, args: &[String]) -> Res<()> {
    let usage = "usage: 5w batch < edits (one write command per line, e.g. `accept 4`)";
    if !args.is_empty() {
        bail!("{usage}");
    }
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| e.to_string())?;
    let mut lines = Vec::new();
    for (n, l) in input.lines().enumerate() {
        let at = n + 1;
        let words = split_words(l).map_err(|e| format!("batch line {at}: {e}"))?;
        let Some(cmd) = words.first() else { continue };
        if !BATCH_COMMANDS.contains(&cmd.as_str()) {
            if cmd == "submit" || cmd == "reject" {
                bail!(
                    "batch line {at}: {cmd} writes a review ref, not a queue commit — run it on its own, there is no commit to batch"
                );
            }
            bail!(
                "batch line {at}: {cmd} is not a batch edit (takes {})",
                BATCH_COMMANDS.join(" ")
            );
        }
        // `batch` is holding stdin, so a line that would read its value from
        // there gets EOF — an empty body. Every spelling that takes `-` is
        // refused before anything runs.
        let body_value = match words.get(3).map(String::as_str) {
            Some("--append") => words.get(4),
            _ => words.get(3),
        };
        let from_stdin = words
            .windows(2)
            .any(|w| w[0] == "--body" && w[1] == "-")
            .then_some("--body")
            .or_else(|| {
                (cmd == "set"
                    && words.get(2).is_some_and(|f| f == "body")
                    && body_value.is_some_and(|v| v == "-"))
                .then_some("the body")
            });
        if let Some(what) = from_stdin {
            bail!("batch line {at}: stdin holds the batch; give {what} its text inline");
        }
        lines.push((at, words));
    }
    if lines.is_empty() {
        bail!("{usage}");
    }
    store::batch(repo, || {
        for (at, words) in &lines {
            run(repo, &words[0], &words[1..])
                .map_err(|e| format!("batch line {at}: {e}; nothing committed"))?;
        }
        Ok(())
    })
}

/// A line split into words as a shell would for these commands: whitespace
/// separates, '…' and "…" quote, and a backslash escapes the next character
/// (outside single quotes).
fn split_words(line: &str) -> Res<Vec<String>> {
    let mut words = Vec::new();
    let (mut word, mut started) = (String::new(), false);
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some('"') | None, '\\') => {
                word.push(chars.next().ok_or("a trailing \\ escapes nothing")?);
                started = true;
            }
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                started = true;
            }
            (None, c) if c.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (None, c) => {
                word.push(c);
                started = true;
            }
        }
    }
    if let Some(q) = quote {
        bail!("unclosed {q}");
    }
    if started {
        words.push(word);
    }
    Ok(words)
}
