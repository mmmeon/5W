//! `.5w.toml` — read with a small TOML subset parser, so the tool has no
//! dependencies. Supported: `[table]` headers, bare/quoted/dotted keys, basic and
//! literal strings (single and triple quoted), integers, booleans, and arrays of
//! those. That is everything the config uses.

use crate::bail;
use crate::util::Res;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub enum Val {
    Str(String),
    Int(i64),
    Bool(bool),
    Arr(Vec<Val>),
}

pub fn parse_toml(src: &str) -> Res<Vec<(String, Val)>> {
    Ok(parse_lines(src)
        .map_err(one_line)?
        .into_iter()
        .map(|(k, v, _)| (k, v))
        .collect())
}

/// A refusal is one line: text the config supplies (a quoted key, a lane name)
/// can carry a newline, which is written as its escape.
fn one_line(e: String) -> String {
    e.chars()
        .map(|c| {
            if c.is_control() {
                c.escape_default().to_string()
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// A value that can become a ref, a path, a name or part of a one-line refusal:
/// no control character.
pub fn is_one_line(v: &str) -> bool {
    !v.chars().any(char::is_control)
}

/// A name `git check-ref-format --branch` accepts, read without running git: no
/// leading `-` (an option to every git command it reaches), not `HEAD`, and a
/// valid ref under `refs/heads/`.
pub fn is_branch_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name != "HEAD"
        && name != "@"
        && !name.contains("..")
        && !name.contains("@{")
        && !name.ends_with('.')
        && !name
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || b" ~^:?*[\\".contains(&b))
        && name
            .split('/')
            .all(|c| !c.is_empty() && !c.starts_with('.') && !c.ends_with(".lock"))
}

/// Whether `v` may name the agent or the model that did a task's work, or be a
/// param's value: 1 to 80 letters, digits and `._:/@+-[]`, the first a letter or
/// digit, all ASCII. No space or control character, so a value never adds a line
/// to the event it is written in, restyles a terminal or holds a sentence.
pub fn is_worker_value(v: &str) -> bool {
    v.len() <= 80
        && v.starts_with(|c: char| c.is_ascii_alphanumeric())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/@+-[]".contains(&b))
}

/// Whether `k` may name a param of the run: 1 to 32 of `a-z`, `0-9`, `_` and
/// `-`, starting with a letter.
pub fn is_param_key(k: &str) -> bool {
    k.len() <= 32
        && k.starts_with(|c: char| c.is_ascii_lowercase())
        && k.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}

/// Whether a doc a brief cites may be `p`: a relative path inside the checkout by
/// its text, outside any `.git` (case aside). Not a parse refusal: a brief skips
/// a doc that is not (`tasks::inside`) and `doctor` notes it.
pub fn doc_path_ok(p: &str) -> bool {
    is_one_line(p)
        && crate::util::stays_inside(p)
        && !std::path::Path::new(p)
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
}

/// Whether `value` may stand for `key` (an array key's entries one by one): every
/// check `from_toml` makes of a string, so a config that does not parse is read
/// for its names (`store::said`) by the same rules. The queue and archive are
/// written, and the links file is read: each a relative path inside the checkout
/// and outside any `.git` (case aside: some filesystems ignore it), the queue's
/// three never read as an option. The docs a brief cites are not judged here: a
/// path outside the checkout is skipped when a brief is built. The trunk
/// reaches git as a branch name. Err: the refusal, `config: <key> ...`.
pub fn valid_name(key: &str, value: &str) -> Res<()> {
    let v = value;
    // Quoted, escaped and cut short: the value may be a whole line of a file.
    let q = format!("\"{}\"", crate::util::shown(v, 80));
    // A doc entry is judged by `doc_path_ok` where a brief is built, not here.
    let doc = matches!(key, "delegate.context" | "delegate.area_docs");
    if !is_one_line(v) && !free_text(key) && !doc {
        bail!("config: {key} must not hold a control character: {q}");
    }
    let in_checkout = doc_path_ok;
    match key {
        "file" | "archive" | "worktrees.links_file" if v.starts_with('-') || !in_checkout(v) => {
            bail!(
                "config: {key} must be a relative path inside the checkout, with no .. or .git and not starting with -: {q}"
            )
        }
        "trunk" if !is_branch_name(v) => bail!(
            "config: trunk must be a branch name git accepts (git check-ref-format --branch), not starting with -: {q}"
        ),
        _ => Ok(()),
    }
}

/// Whether `src`, a config text, is refused for a name it gives (`valid_name`, or
/// `file` and `archive` naming one file) and not for its syntax, a key or a
/// value's type: the break that upgrading 5w does not mend (`store::repair_fix`).
pub fn refused_name(src: &str) -> bool {
    let Ok(kv) = parse_toml(src) else {
        return false;
    };
    let last = |key: &str| {
        kv.iter().rev().find_map(|(k, v)| match v {
            Val::Str(s) if k == key => Some(s.clone()),
            _ => None,
        })
    };
    let bad = kv.iter().any(|(k, v)| match v {
        Val::Str(s) => valid_name(k, s).is_err(),
        Val::Arr(a) => a
            .iter()
            .any(|x| matches!(x, Val::Str(s) if valid_name(k, s).is_err())),
        _ => false,
    });
    bad || matches!((last("file"), last("archive")), (Some(f), Some(a)) if same_file(&f, &a))
}

/// Whether the queue and its archive name one file, by their text (`./` and
/// case aside; Unicode case is folded, normalization is not, std having none):
/// every write would put both documents in it.
pub fn same_file(a: &str, b: &str) -> bool {
    let parts = |p: &str| -> Vec<String> {
        std::path::Path::new(p)
            .components()
            .filter(|c| !matches!(c, std::path::Component::CurDir))
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    parts(a) == parts(b)
}

/// Keys whose text is prose or a command, never a ref, a path or refusal text:
/// they may hold tabs and run to several lines. Every other string is one line.
fn free_text(key: &str) -> bool {
    matches!(
        key,
        "delegate.footer" | "delegate.conventions" | "worktrees.install" | "review.checklist"
    ) || key.starts_with("levels.")
        || key
            .strip_prefix("lanes.")
            .is_some_and(|l| l.ends_with(".note"))
}

/// `parse_toml`, keeping the line each key is on, for errors that name it.
fn parse_lines(src: &str) -> Res<Vec<(String, Val, usize)>> {
    let b = src.as_bytes();
    let mut i = 0;
    let mut table = String::new();
    let mut out = Vec::new();
    let line = |i: usize| src[..i.min(src.len())].matches('\n').count() + 1;
    loop {
        skip_blank(b, &mut i);
        if i >= b.len() {
            break;
        }
        if b[i] == b'[' {
            // The ] closes the header on its own line, never a later header's.
            let row = src[i..].split('\n').next().unwrap_or_default();
            let Some(end) = row.find(']') else {
                bail!("config line {}: unclosed [", line(i))
            };
            table = src[i + 1..i + end].trim().to_string();
            i += end + 1;
            eol(b, &mut i).map_err(|e| format!("config line {}: {e}", line(i)))?;
            continue;
        }
        let at = line(i);
        let r = (|| -> Res<(String, Val)> {
            let key = parse_key(b, &mut i)?;
            skip_sp(b, &mut i);
            if b.get(i) != Some(&b'=') {
                bail!("expected = after {}", crate::util::shown(&key, 80));
            }
            i += 1;
            skip_sp(b, &mut i);
            let v = parse_val(b, &mut i)?;
            eol(b, &mut i)?;
            Ok((key, v))
        })();
        let (key, v) = r.map_err(|e| format!("config line {}: {e}", line(i)))?;
        out.push((
            if table.is_empty() {
                key
            } else {
                format!("{table}.{key}")
            },
            v,
            at,
        ));
    }
    Ok(out)
}

fn skip_sp(b: &[u8], i: &mut usize) {
    while *i < b.len() && (b[*i] == b' ' || b[*i] == b'\t') {
        *i += 1;
    }
}

fn skip_blank(b: &[u8], i: &mut usize) {
    loop {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
        if *i < b.len() && b[*i] == b'#' {
            while *i < b.len() && b[*i] != b'\n' {
                *i += 1;
            }
        } else {
            return;
        }
    }
}

fn eol(b: &[u8], i: &mut usize) -> Res<()> {
    skip_sp(b, i);
    if *i < b.len() && b[*i] == b'#' {
        while *i < b.len() && b[*i] != b'\n' {
            *i += 1;
        }
    }
    if *i < b.len() && b[*i] == b'\r' {
        *i += 1;
    }
    if *i < b.len() && b[*i] != b'\n' {
        bail!("unexpected {:?}", b[*i] as char);
    }
    Ok(())
}

fn parse_key(b: &[u8], i: &mut usize) -> Res<String> {
    let mut key = String::new();
    loop {
        if b.get(*i) == Some(&b'"') {
            key.push_str(&basic(b, i)?);
        } else {
            let s = *i;
            while *i < b.len() && (b[*i].is_ascii_alphanumeric() || b[*i] == b'_' || b[*i] == b'-')
            {
                *i += 1;
            }
            if s == *i {
                bail!("expected a key");
            }
            key.push_str(std::str::from_utf8(&b[s..*i]).unwrap());
        }
        skip_sp(b, i);
        if b.get(*i) == Some(&b'.') {
            *i += 1;
            skip_sp(b, i);
            key.push('.');
        } else {
            return Ok(key);
        }
    }
}

fn parse_val(b: &[u8], i: &mut usize) -> Res<Val> {
    match b.get(*i) {
        Some(b'"') => Ok(Val::Str(basic(b, i)?)),
        Some(b'\'') => Ok(Val::Str(literal(b, i)?)),
        Some(b'[') => {
            *i += 1;
            let mut v = Vec::new();
            loop {
                skip_blank(b, i);
                match b.get(*i) {
                    None => bail!("unterminated array"),
                    Some(b']') => {
                        *i += 1;
                        return Ok(Val::Arr(v));
                    }
                    _ => {}
                }
                v.push(parse_val(b, i)?);
                skip_blank(b, i);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b']') => {}
                    _ => bail!("expected , or ] in array"),
                }
            }
        }
        _ => {
            let s = *i;
            while *i < b.len() && (b[*i].is_ascii_alphanumeric() || b[*i] == b'-' || b[*i] == b'_')
            {
                *i += 1;
            }
            let w = std::str::from_utf8(&b[s..*i]).unwrap();
            match w {
                "true" => Ok(Val::Bool(true)),
                "false" => Ok(Val::Bool(false)),
                _ => w
                    .replace('_', "")
                    .parse()
                    .map(Val::Int)
                    .map_err(|_| format!("bad value \"{}\"", crate::util::shown(w, 80))),
            }
        }
    }
}

fn basic(b: &[u8], i: &mut usize) -> Res<String> {
    let multi = b[*i..].starts_with(b"\"\"\"");
    *i += if multi { 3 } else { 1 };
    if multi {
        if b[*i..].starts_with(b"\r\n") {
            *i += 2;
        } else if b.get(*i) == Some(&b'\n') {
            *i += 1;
        }
    }
    let mut out: Vec<u8> = Vec::new();
    loop {
        let Some(&c) = b.get(*i) else {
            bail!("unterminated string")
        };
        if multi && b[*i..].starts_with(b"\"\"\"") {
            *i += 3;
            break;
        }
        if !multi && c == b'"' {
            *i += 1;
            break;
        }
        if !multi && c == b'\n' {
            bail!("newline in string");
        }
        if c == b'\\' {
            *i += 1;
            let Some(&e) = b.get(*i) else {
                bail!("unterminated escape")
            };
            *i += 1;
            match e {
                b'n' => out.push(b'\n'),
                b't' => out.push(b'\t'),
                b'r' => out.push(b'\r'),
                b'"' => out.push(b'"'),
                b'\\' => out.push(b'\\'),
                b'u' | b'U' => {
                    let n = if e == b'u' { 4 } else { 8 };
                    let hex =
                        std::str::from_utf8(b.get(*i..*i + n).unwrap_or_default()).unwrap_or("");
                    let ch = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
                    let Some(ch) = ch else {
                        bail!("bad unicode escape")
                    };
                    *i += n;
                    out.extend_from_slice(ch.to_string().as_bytes());
                }
                b'\n' if multi => {
                    while *i < b.len() && b[*i].is_ascii_whitespace() {
                        *i += 1;
                    }
                }
                _ => bail!("bad escape \\{}", e as char),
            }
            continue;
        }
        out.push(c);
        *i += 1;
    }
    String::from_utf8(out).map_err(|_| "invalid utf-8 in string".into())
}

fn literal(b: &[u8], i: &mut usize) -> Res<String> {
    let multi = b[*i..].starts_with(b"'''");
    *i += if multi { 3 } else { 1 };
    if multi && b.get(*i) == Some(&b'\n') {
        *i += 1;
    }
    let s = *i;
    loop {
        if *i >= b.len() {
            bail!("unterminated string");
        }
        if multi && b[*i..].starts_with(b"'''") {
            let v = std::str::from_utf8(&b[s..*i]).unwrap().to_string();
            *i += 3;
            return Ok(v);
        }
        if !multi && b[*i] == b'\'' {
            let v = std::str::from_utf8(&b[s..*i]).unwrap().to_string();
            *i += 1;
            return Ok(v);
        }
        *i += 1;
    }
}

/// The version a `.5w.toml` requires when this 5w is older than that.
pub fn requires_newer(src: &str) -> Option<String> {
    // The one `from_toml` checks: a key given twice reads as its last.
    match parse_toml(src)
        .ok()?
        .into_iter()
        .rev()
        .find(|(k, _)| k == "requires")?
    {
        (_, Val::Str(r)) if crate::upkeep::newer_than_this(&r) => Some(r),
        _ => None,
    }
}

/// Every top-level `requires` in a `.5w.toml`, in order, as (line, value): the
/// last is the pin. Text the parser cannot read (a newer 5w's syntax) is read
/// line by line, so `self-update` and `update-files --pin` still find it.
pub fn requires_lines(src: &str) -> Vec<(usize, String)> {
    if let Ok(kv) = parse_lines(src) {
        return kv
            .into_iter()
            .filter(|(k, _, _)| k == "requires")
            .map(|(_, v, n)| match v {
                Val::Str(s) => (n, s),
                _ => (n, String::new()),
            })
            .collect();
    }
    let mut out = Vec::new();
    for (i, l) in src.lines().enumerate() {
        if l.trim_start().starts_with('[') {
            break;
        }
        if let Some((k, v)) = l.split_once('=')
            && k.trim() == "requires"
        {
            out.push((i + 1, v.trim().trim_matches('"').to_string()));
        }
    }
    out
}

// --- typed config ---------------------------------------------------------------

/// What a lane's work needs, whatever the project calls the lane. Behaviour
/// follows the kind; the name is the project's own vocabulary (`>game` can be a
/// manual lane).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaneKind {
    /// Anything can do it from the repository alone.
    Agent,
    /// Needs access an agent may not have: a machine, an account, a secret.
    Restricted,
    /// A person doing it by hand, outside the repository.
    Manual,
    /// A call only the owner makes.
    Decision,
}

impl LaneKind {
    pub fn parse(s: &str) -> Option<LaneKind> {
        Some(match s {
            "agent" => LaneKind::Agent,
            "restricted" => LaneKind::Restricted,
            "manual" => LaneKind::Manual,
            "decision" => LaneKind::Decision,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            LaneKind::Agent => "agent",
            LaneKind::Restricted => "restricted",
            LaneKind::Manual => "manual",
            LaneKind::Decision => "decision",
        }
    }
    pub fn delegable(self) -> bool {
        matches!(self, LaneKind::Agent | LaneKind::Restricted)
    }
    pub fn close(self) -> &'static str {
        if self == LaneKind::Decision {
            "decided"
        } else {
            "self"
        }
    }
    fn note(self) -> Option<&'static str> {
        match self {
            LaneKind::Restricted => {
                Some("needs access an agent may not have: a machine, an account, a secret")
            }
            _ => None,
        }
    }
    fn refuse(self) -> Option<&'static str> {
        match self {
            LaneKind::Manual => Some("manual — a person does this by hand, outside the repository"),
            LaneKind::Decision => Some("a decision only the owner can make, not work to hand off"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Lane {
    pub name: String,
    pub kind: LaneKind,
    /// Shown by `ready` and accepted by `delegate`.
    pub delegable: bool,
    /// The flag `done` requires and the `via:` it records: `self` means `--self`.
    pub close: String,
    /// Tasks on this lane live under their own heading instead of the open one.
    pub section: Option<String>,
    /// One line printed in a brief for this lane.
    pub note: Option<String>,
    /// Why `delegate` refuses a non-delegable lane.
    pub refuse: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Config {
    /// The oldest 5w this project works with.
    pub requires: Option<String>,
    pub file: String,
    /// Where `archive` moves closed tasks.
    pub archive: String,
    /// Longest task line text; longer is split into title and body. 0: no limit.
    pub title_max: usize,
    pub trunk: Option<String>,
    pub perennial: Vec<String>,
    pub commit_prefix: String,
    pub open_section: String,
    pub done_section: String,
    pub default_lane: String,
    pub levels: BTreeMap<u8, String>,
    pub lanes: Vec<Lane>,
    pub require_task: bool,
    /// Ship records each landing, and a trunk push's code needs a record (`ci`).
    pub gate_trunk: bool,
    pub wt_root: Option<String>,
    pub links_file: String,
    pub install: Option<String>,
    pub install_marker: Option<String>,
    /// Gitignored paths ship may delete with a worktree without asking.
    pub disposable: Vec<String>,
    pub context_docs: Vec<String>,
    pub area_docs: Vec<String>,
    /// Doctor notes a cited doc over this many KiB (0 turns the note off).
    pub doc_max_kb: usize,
    pub conventions: Vec<String>,
    pub brief_footer: Option<String>,
    pub checklist: Vec<String>,
    pub cmd_tasks: String,
    pub cmd_wt: String,
    pub cmd_ship: String,
    /// The text read from the trunk checkout's working copy, when that is where
    /// the config came from: what an uncommitted edit is told apart by.
    pub checkout_text: Option<String>,
}

impl Lane {
    pub fn of_kind(name: &str, kind: LaneKind) -> Lane {
        Lane {
            name: name.into(),
            kind,
            delegable: kind.delegable(),
            close: kind.close().into(),
            section: None,
            note: kind.note().map(String::from),
            refuse: kind.refuse().map(String::from),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let lane = |name: &str, kind| Lane::of_kind(name, kind);
        Config {
            requires: None,
            file: "TASKS.md".into(),
            archive: "DONE.md".into(),
            title_max: 120,
            trunk: None,
            perennial: vec![],
            commit_prefix: "chore(tasks)".into(),
            open_section: "## Open".into(),
            done_section: "## Done".into(),
            default_lane: "agent".into(),
            levels: BTreeMap::from([
                (1, "mechanical — a small fast model".into()),
                (2, "standard implementation — a mid model".into()),
                (3, "design judgement — the strongest model".into()),
                (
                    4,
                    "open research — the strongest model, and review the reasoning".into(),
                ),
            ]),
            lanes: vec![
                lane("agent", LaneKind::Agent),
                lane("restricted", LaneKind::Restricted),
                lane("manual", LaneKind::Manual),
                lane("owner", LaneKind::Decision),
            ],
            require_task: false,
            gate_trunk: false,
            wt_root: None,
            links_file: ".worktree-links".into(),
            install: None,
            install_marker: None,
            disposable: vec!["node_modules".into(), "target".into(), ".next".into()],
            context_docs: vec![],
            area_docs: vec!["README.md".into(), "FINDINGS.md".into(), "DESIGN.md".into()],
            doc_max_kb: 100,
            conventions: vec![],
            brief_footer: None,
            checklist: vec![],
            cmd_tasks: "5w".into(),
            cmd_wt: "5w wt".into(),
            cmd_ship: "5w ship".into(),
            checkout_text: None,
        }
    }
}

impl Config {
    pub fn from_toml(src: &str) -> Res<Config> {
        Self::read(src).map_err(one_line)
    }

    fn read(src: &str) -> Res<Config> {
        let kv = parse_lines(src)?;
        // An error about a key names its line: `config: x` becomes `config line N: x`.
        let at = |n: usize| {
            move |e: String| match e.strip_prefix("config: ") {
                Some(rest) => format!("config line {n}: {rest}"),
                None => e,
            }
        };
        // The pin first: a project written for a newer 5w may use keys this one
        // does not know, and "unknown key" would hide the real problem.
        // A key given twice reads as its last, here as everywhere.
        if let Some((_, v, n)) = kv.iter().rev().find(|(k, _, _)| k == "requires") {
            match v {
                Val::Str(r) => crate::upkeep::check_requires(r).map_err(at(*n))?,
                _ => return Err(at(*n)("config: requires must be a version string".into())),
            }
        }
        let mut c = Config::default();
        // Every string, an array's entries too, judged by `valid_name`.
        let s = |v: &Val, k: &str| -> Res<String> {
            match v {
                Val::Str(s) => valid_name(k, s).map(|()| s.clone()),
                _ => Err(format!("config: {k} must be a string")),
            }
        };
        let arr = |v: &Val, k: &str| -> Res<Vec<String>> {
            match v {
                Val::Arr(a) => a.iter().map(|x| s(x, k)).collect(),
                _ => Err(format!("config: {k} must be an array of strings")),
            }
        };
        let boolean = |v: &Val, k: &str| -> Res<bool> {
            match v {
                Val::Bool(b) => Ok(*b),
                _ => Err(format!("config: {k} must be true or false")),
            }
        };
        // Lane fields are collected raw and resolved after the loop, because the
        // kind decides the defaults and may be written after the fields.
        #[derive(Default)]
        struct RawLane {
            kind: Option<(String, usize)>,
            delegable: Option<bool>,
            close: Option<String>,
            section: Option<String>,
            note: Option<String>,
            refuse: Option<String>,
        }
        let mut raw: Vec<(String, RawLane)> = Vec::new();
        let mut default_at = 0;
        for (k, v, n) in &kv {
            let mut one = || -> Res<()> {
                match k.as_str() {
                    "requires" => c.requires = Some(s(v, k)?),
                    "file" => c.file = s(v, k)?,
                    "archive" => c.archive = s(v, k)?,
                    "title_max" => match v {
                        Val::Int(n) if *n >= 0 => c.title_max = *n as usize,
                        _ => bail!("config: title_max must be a non-negative integer"),
                    },
                    "trunk" => c.trunk = Some(s(v, k)?),
                    "perennial" => c.perennial = arr(v, k)?,
                    "commit_prefix" => c.commit_prefix = s(v, k)?,
                    "default_lane" => {
                        c.default_lane = s(v, k)?;
                        default_at = *n;
                    }
                    "require_task" => c.require_task = boolean(v, k)?,
                    "gate_trunk" => c.gate_trunk = boolean(v, k)?,
                    "sections.open" => c.open_section = s(v, k)?,
                    "sections.done" => c.done_section = s(v, k)?,
                    "worktrees.root" => c.wt_root = Some(s(v, k)?),
                    "worktrees.links_file" => c.links_file = s(v, k)?,
                    "worktrees.install" => c.install = Some(s(v, k)?),
                    "worktrees.install_marker" => c.install_marker = Some(s(v, k)?),
                    "worktrees.disposable" => c.disposable = arr(v, k)?,
                    "delegate.context" => c.context_docs = arr(v, k)?,
                    "delegate.area_docs" => c.area_docs = arr(v, k)?,
                    "delegate.doc_max_kb" => match v {
                        Val::Int(n) if *n >= 0 => c.doc_max_kb = *n as usize,
                        _ => bail!("config: delegate.doc_max_kb must be a non-negative integer"),
                    },
                    "delegate.conventions" => c.conventions = arr(v, k)?,
                    "delegate.footer" => c.brief_footer = Some(s(v, k)?),
                    "review.checklist" => c.checklist = arr(v, k)?,
                    "commands.tasks" => c.cmd_tasks = s(v, k)?,
                    "commands.wt" => c.cmd_wt = s(v, k)?,
                    "commands.ship" => c.cmd_ship = s(v, k)?,
                    _ if k.starts_with("levels.") => {
                        let n: u8 = k[7..]
                            .parse()
                            .map_err(|_| format!("config: bad level key {k}"))?;
                        if !(1..=4).contains(&n) {
                            bail!("config: levels run 1 to 4, not {n}");
                        }
                        c.levels.insert(n, s(v, k)?);
                    }
                    _ if k.starts_with("lanes.") => {
                        let rest = &k[6..];
                        let Some((name, field)) = rest.split_once('.') else {
                            bail!("config: bad lane key {}", crate::util::shown(k, 80))
                        };
                        if !name.bytes().all(|b| b.is_ascii_lowercase()) {
                            bail!(
                                "config: lane names are lowercase letters: {}",
                                crate::util::shown(name, 80)
                            );
                        }
                        let idx = match raw.iter().position(|(n, _)| n == name) {
                            Some(i) => i,
                            None => {
                                raw.push((name.to_string(), RawLane::default()));
                                raw.len() - 1
                            }
                        };
                        let l = &mut raw[idx].1;
                        match field {
                            "kind" => l.kind = Some((s(v, k)?, *n)),
                            "delegable" => l.delegable = Some(boolean(v, k)?),
                            "close" => l.close = Some(s(v, k)?),
                            "section" => l.section = Some(s(v, k)?),
                            "note" => l.note = Some(s(v, k)?),
                            "refuse" => l.refuse = Some(s(v, k)?),
                            _ => bail!("config: unknown lane field {}", crate::util::shown(k, 80)),
                        }
                    }
                    _ => bail!(
                        "config: unknown key {} (this is 5w {}; a newer one may know it — set `requires` to say which)",
                        crate::util::shown(k, 80),
                        crate::upkeep::VERSION
                    ),
                }
                Ok(())
            };
            one().map_err(at(*n))?;
        }
        // A config that names lanes replaces the defaults wholesale.
        if !raw.is_empty() {
            c.lanes = raw
                .into_iter()
                .map(|(name, r)| {
                    // Without `kind`, infer it from the older flags, so existing
                    // configs keep their meaning.
                    let kind = match &r.kind {
                        Some((k, n)) => LaneKind::parse(k).ok_or_else(|| {
                            at(*n)(format!(
                                "config: lanes.{name}.kind must be agent, restricted, manual or decision, not \"{}\"",
                                crate::util::shown(k, 80)
                            ))
                        })?,
                        None if r.close.as_deref() == Some("decided") => LaneKind::Decision,
                        None if r.delegable == Some(false) => LaneKind::Manual,
                        None => LaneKind::Agent,
                    };
                    let mut l = Lane::of_kind(&name, kind);
                    if let Some(d) = r.delegable {
                        l.delegable = d;
                    }
                    if let Some(cl) = r.close {
                        l.close = cl;
                    }
                    l.section = r.section;
                    if r.note.is_some() {
                        l.note = r.note;
                    }
                    if r.refuse.is_some() {
                        l.refuse = r.refuse;
                    }
                    Ok(l)
                })
                .collect::<Res<Vec<Lane>>>()?;
        }
        if same_file(&c.file, &c.archive) {
            bail!(
                "config: file and archive must name two files, not both \"{}\"",
                crate::util::shown(&c.file, 80)
            );
        }
        if !c.lanes.iter().any(|l| l.name == c.default_lane) {
            let e = format!(
                "config: default_lane {} is not a configured lane",
                c.default_lane
            );
            return Err(if default_at > 0 { at(default_at)(e) } else { e });
        }
        Ok(c)
    }

    pub fn lane(&self, name: &str) -> Option<&Lane> {
        self.lanes.iter().find(|l| l.name == name)
    }

    pub fn tier(&self, level: Option<u8>) -> String {
        level
            .and_then(|l| self.levels.get(&l).cloned())
            .unwrap_or_else(|| "unrated — size it before delegating".into())
    }

    /// Where an open task on this lane lives.
    pub fn section_for(&self, lane: &str) -> String {
        self.lane(lane)
            .and_then(|l| l.section.clone())
            .unwrap_or_else(|| self.open_section.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_subset() {
        let src = concat!(
            "# comment\n",
            "trunk = \"main\"   # trailing\n",
            "perennial = [\"cloudflare\", 'x']\n",
            "[lanes.agent]\ndelegable = true\n",
            "[lanes.capture]\nkind = \"manual\"\nsection = \"## Capture\"\n",
            "[lanes.legacy]\ndelegable = false\n",
            "[levels]\n1 = \"tiny\"\n",
            "[delegate]\nfooter = \"\"\"\nline one\nline \"two\"\n\"\"\"\n",
        );
        let c = Config::from_toml(src).unwrap();
        assert_eq!(c.trunk.as_deref(), Some("main"));
        assert_eq!(c.perennial, vec!["cloudflare", "x"]);
        assert_eq!(c.lanes.len(), 3);
        let capture = c.lane("capture").unwrap();
        assert!(capture.kind == LaneKind::Manual && !capture.delegable && capture.close == "self");
        // An old-style lane with no kind keeps its meaning.
        assert_eq!(c.lane("legacy").unwrap().kind, LaneKind::Manual);
        assert_eq!(c.levels[&1], "tiny");
        assert_eq!(c.brief_footer.as_deref(), Some("line one\nline \"two\"\n"));
    }

    #[test]
    fn branch_names_are_judged_as_git_judges_them() {
        for name in [
            "main",
            "release/1.x",
            "a-b_c",
            "x@y",
            "-main",
            "--upload-pack=x",
            "HEAD",
            "@",
            "",
            "a..b",
            "a@{1}",
            "a.",
            "a/.b",
            ".a",
            "a.lock",
            "a/b.lock/c",
            "a//b",
            "/a",
            "a/",
            "a b",
            "a~1",
            "a^",
            "a:b",
            "a?",
            "a*",
            "a[b",
            "a\\b",
            "a\tb",
        ] {
            let git = std::process::Command::new("git")
                .args(["check-ref-format", "--branch", name])
                .output()
                .unwrap()
                .status
                .success();
            let ours = is_branch_name(name);
            // git takes `-x` as a branch name, and `@` as the current branch's;
            // 5w takes neither, on purpose.
            if name.starts_with('-') || name == "@" {
                assert!(!ours, "{name:?}");
            } else {
                assert_eq!(ours, git, "{name:?}");
            }
        }
    }

    #[test]
    fn rejects_unknown_keys() {
        assert!(Config::from_toml("nope = 1").is_err());
    }
}
