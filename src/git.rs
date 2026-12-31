use crate::util::Res;
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

fn raw(dir: &Path, args: &[&str], env: &[(&str, &str)], input: Option<&str>) -> Res<Out> {
    let (ok, stdout, stderr) = raw_bytes(dir, args, env, input.map(str::as_bytes))?;
    Ok(Out {
        ok,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr,
    })
}

// --- which repository a call answers for --------------------------------------
//
// Git finds a repository through files: a `.git` directory or gitfile in the
// directory it runs in or any above it. Those are files whoever writes the
// checkout can write, and a gitfile naming a repository with `core.fsmonitor`
// set would have every `git status` here run that command. So no call here
// lets git discover anything: the common git directory is found once, checked
// (`~/.config/5w/repos`, when the owner keeps one), and every call names its
// git directory and work tree outright. A linked worktree's git directory is
// `<common>/worktrees/<id>`, the id found by the path that directory's own
// `gitdir` file links back to — never read from the worktree's gitfile.

/// Where one git call runs: the directory it stands in, the git directory it
/// answers for, and the work tree, if it has one.
#[derive(Clone)]
struct Loc {
    cwd: PathBuf,
    git_dir: PathBuf,
    work_tree: Option<PathBuf>,
}

/// The repository this run answers for.
struct Ctx {
    common: PathBuf,
    bare: bool,
}

static CTX: std::sync::OnceLock<Result<Ctx, String>> = std::sync::OnceLock::new();

/// A worktree the common directory records: its top, as git recorded it, and
/// its git directory. `bad` says why no call runs in it: its path leads
/// through a symlink, its `.git` does not link back, or another records it too.
struct Tree {
    top: PathBuf,
    git_dir: PathBuf,
    bad: Option<String>,
}

/// Each worktree of the repository, read from the common directory; read again
/// when a call names a directory none holds, as after `wt new` adds one.
static TREES: std::sync::Mutex<Vec<Tree>> = std::sync::Mutex::new(Vec::new());

/// Have the next call read the worktrees again: one was added or removed. A
/// stale table would have a call in a new worktree inside the main checkout
/// answer for the main one.
fn forget_trees() {
    TREES.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn ctx() -> Res<&'static Ctx> {
    CTX.get_or_init(discover).as_ref().map_err(Clone::clone)
}

/// The repository the current directory is in, refused when the owner's
/// allowlist does not name it or its common directory points git at another.
/// With the allowlist the repository is found by reading the filesystem, not
/// by asking git (`discover_listed`): git started in a repository reads its
/// config, and one the owner did not list is the caller's.
fn discover() -> Result<Ctx, String> {
    if let Some(file) = hardened() {
        return discover_listed(&file);
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let refused = std::cell::RefCell::new(None);
    // The one call that finds a repository the way git does — ceilings, the
    // owner's safe.directory — and only to name it: rev-parse reads config but
    // runs nothing, and what it names is checked before anything else runs.
    let run = |dir: &Path, args: &[&str]| {
        let mut c = git_cmd();
        c.arg("-C").arg(dir).args(args);
        for k in SCOPE {
            c.env_remove(k);
        }
        c.env("GIT_NO_LAZY_FETCH", "1");
        // git's own words, whatever the user's language: `dubious` reads them.
        // LC_ALL=C also outranks LANGUAGE.
        c.env("LC_ALL", "C");
        c.stdin(Stdio::null());
        c.output().ok().and_then(|o| {
            let err = String::from_utf8_lossy(&o.stderr);
            if let Some(why) = dubious(&err) {
                *refused.borrow_mut() = Some(why);
            }
            o.status
                .success()
                .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
        })
    };
    let out = run(
        &cwd,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--absolute-git-dir",
            "--git-common-dir",
            "--is-bare-repository",
            // Where the work tree's top is from here; empty in a bare repository.
            "--show-cdup",
        ],
    )
    .ok_or_else(|| {
        refused
            .borrow_mut()
            .take()
            .unwrap_or_else(|| "not inside a git repository".into())
    })?;
    let mut lines = out.lines();
    let (Some(git_dir), Some(common), Some(bare)) = (lines.next(), lines.next(), lines.next())
    else {
        return Err("not inside a git repository".into());
    };
    let cdup = lines.next().unwrap_or("");
    let canon = |p: &Path| std::fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()));
    let (git_dir, common) = (canon(Path::new(git_dir))?, canon(Path::new(common))?);
    // A git directory holding `commondir` is read by git as a linked
    // worktree's: config and hooks come from wherever that names. Only one in
    // `<common>/worktrees` is; a main git directory with one is refused.
    for d in [&git_dir, &common] {
        let commondir = d.join("commondir");
        let linked = d.parent() == Some(common.join("worktrees").as_path());
        if commondir.symlink_metadata().is_ok() && (d == &common || !linked) {
            return Err(format!(
                "{} makes git read another repository's config; remove it",
                commondir.display()
            ));
        }
    }
    // A linked worktree of a bare repository is not bare itself; the
    // repository is, and has no main work tree. Asked only from a linked
    // worktree: anywhere else rev-parse answered for the common directory.
    let bare = bare == "true"
        || (git_dir != common
            && run(
                &common,
                &[
                    &format!("--git-dir={}", common.display()),
                    "config",
                    "--type=bool",
                    "core.bare",
                ],
            )
            .is_some_and(|v| v.trim() == "true"));
    // The main work tree is taken to be the common directory's parent, as git's
    // own `worktree list` takes it. A git directory kept elsewhere
    // (`--separate-git-dir`, a submodule's under its superproject's .git) has
    // another, and every call would name the wrong one.
    // Run inside the git directory itself (as a server's hooks are), git
    // names no work tree to compare.
    if !bare && !canon(&cwd)?.starts_with(&git_dir) {
        let top = canon(&cwd.join(cdup))?;
        let main = common.parent().filter(|_| common.ends_with(".git"));
        if main.is_none() || (git_dir == common && main != Some(top.as_path())) {
            return Err(format!(
                "{} is not the .git directory of the checkout at {} (a separate git directory, or a submodule's); 5w runs in a checkout that holds its .git",
                common.display(),
                top.display()
            ));
        }
    }
    Ok(Ctx { common, bare })
}

/// git's refusal of a repository another user owns, as one line naming the fix.
/// The path is the rest of git's line up to its closing quote: a path may hold
/// a `'` itself.
fn dubious(stderr: &str) -> Option<String> {
    let rest = stderr
        .split("detected dubious ownership in repository at '")
        .nth(1)?;
    let line = rest.lines().next()?;
    let path = &line[..line.rfind('\'')?];
    Some(format!(
        "git will not open {path}: another user owns it (dubious ownership); the owner trusts it with `git config --global --add safe.directory {}`",
        crate::util::shell_word(path)
    ))
}

/// The owner's repository allowlist: `$XDG_CONFIG_HOME/5w/repos`, else
/// `~/.config/5w/repos`.
fn allowlist() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".config"))
        })?;
    Some(base.join("5w").join("repos"))
}

/// The allowlist, when it exists: hardened mode. Then the worktree settings
/// that pick where 5w writes and what it runs — the root, the install command
/// and its marker, the link list — come only from git config, never from the
/// checkout (`store::Repo::wt_root`, `wt::install`, `wt::patterns`).
pub fn hardened() -> Option<PathBuf> {
    allowlist().filter(|f| f.symlink_metadata().is_ok())
}

/// The checkouts (or bare repositories) the allowlist admits, in its order,
/// and a line for each entry it does not because another's territory is
/// unknown; `None` without one.
pub fn allowed_roots() -> Res<Option<(Vec<PathBuf>, Vec<String>)>> {
    let Some(f) = hardened() else {
        return Ok(None);
    };
    let l = listed(&f)?;
    let unknown = l.inner.iter().filter(|i| matches!(i.why, Why::Unknown(_)));
    let mut lines: Vec<String> = Vec::new();
    for i in unknown {
        let line = refused_inner(i, &f);
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    let roots = l.admitted.into_iter().map(|a| {
        let root = a.g.parent().filter(|_| a.g.ends_with(".git"));
        root.unwrap_or(&a.g).to_path_buf()
    });
    Ok(Some((roots.collect(), lines)))
}

/// What the allowlist admits, and the entries it names that admit nothing,
/// with why.
struct Listed {
    admitted: Vec<Admitted>,
    /// One for each other entry whose territory holds it.
    inner: Vec<Inner>,
    /// An entry both a checkout and a git directory: its real root, the
    /// entry as written.
    ambiguous: Vec<(PathBuf, PathBuf)>,
}

struct Admitted {
    /// The git directory, by real path.
    g: PathBuf,
    /// The entry as written.
    entry: PathBuf,
    /// Every path its symlinks pass through.
    steps: Vec<PathBuf>,
}

/// An entry inside another's territory, or that passes through it, or that may
/// for all 5w can read.
struct Inner {
    /// The git directory it would admit.
    g: PathBuf,
    /// The entry as written.
    entry: PathBuf,
    /// The outer entry's root as written: what the owner listed.
    outer: PathBuf,
    /// The outer entry's real root, or its written one where nothing is there.
    outer_root: PathBuf,
    why: Why,
}

enum Why {
    /// Its written path or its real one is inside.
    Inside,
    /// Only a step its symlinks take is.
    Through,
    /// The outer entry's territory is not all known: what could not be read.
    Unknown(String),
}

/// Why the entry `i` of the allowlist `file` admits nothing, and the fix.
fn refused_inner(i: &Inner, file: &Path) -> String {
    let shown = |p: &Path| esc_text(&p.display().to_string());
    let (entry, file, outer) = (shown(&i.entry), shown(file), shown(&i.outer));
    let (how, fix) = match &i.why {
        Why::Inside => ("lies inside", "moves it out"),
        Why::Through => (
            "passes through",
            "lists a path that does not, if that repository is theirs",
        ),
        Why::Unknown(what) => {
            return format!(
                "{entry} is in {file} but so is {outer}, whose worktrees 5w cannot tell: it cannot read {what}; {entry} admits nothing until the owner makes that readable or takes {outer} off the list"
            );
        }
    };
    format!(
        "{entry} is in {file} but {how} {outer}, a listed repository's checkout or worktrees, which the caller writes; it admits nothing: the owner {fix}"
    )
}

/// One line of the allowlist, read.
struct Entry {
    /// As written, `~` expanded and `.`/`..` taken out by name.
    entry: PathBuf,
    /// The root as written: the entry, or its parent when it names `.git`.
    written: PathBuf,
    /// The root's real path, when it exists.
    root: Option<PathBuf>,
    /// What kept its real path from being read, but that nothing is there.
    unread: Option<String>,
    /// Every path passed through from `written` to `root` (`walk`).
    steps: Vec<PathBuf>,
    /// The git directory it admits, unless another entry's territory holds it.
    g: Option<PathBuf>,
    ambiguous: bool,
}

/// The allowlist's entries, a line each, absolute or under `~/`; `#` starts a
/// comment. Kept by hand by the owner.
///
/// An entry is a checkout's root (`<root>/.git` is read as `<root>`), and
/// admits that checkout's `.git` only while it is a directory there — not a
/// symlink, not a gitfile: either would have 5w read whatever git directory
/// it names. An entry with no `.git` in it that is a git directory itself is
/// a bare repository, and admits that directory; one that is a git directory
/// and holds a `.git` too is ambiguous and admits nothing. Symlinks in the
/// entry's own path are followed.
///
/// An entry whose path lies inside another entry's territory — as written,
/// real, or at any step its symlinks take between the two (`walk`) — admits
/// nothing: whoever writes that territory can swap the directory for a
/// symlink to a repository of theirs, or write the nested `.git/config`. The
/// real path alone would not do: after the swap it is wherever the caller
/// chose. An entry's territory is its root, as written and real; the
/// worktrees its git directory records; `FIVEW_WT_ROOT`; and the default
/// worktree roots, `../.<repo>` and `../<repo>-wt`. A `5w.worktreeRoot` is not: reading it is a
/// git process per entry, in config the owner of another entry may have
/// broken, on every run. `doctor` names an entry under the current
/// repository's configured root instead (`inner_entry_notes`).
///
/// Whether an entry is inner depends on the allowlist's text, the real paths
/// of the entries' roots, the environment, and files under a listed `.git`.
/// Every entry claims its territory whether or not it admits anything (one
/// the caller made ambiguous, or one that does not exist, still does, from
/// its written path). An inner entry is reached through directories the caller
/// writes, so where its real path leads, and the worktree records there, can
/// be the caller's choice: swapped for a symlink it can have other entries
/// refused. It keeps those claims all the same, since a symlink of the
/// owner's looks alike, and dropping what that one leads to would admit
/// entries inside it. The other way round, a claim the caller can take away
/// (a real path moved off, an inner entry's records) can admit an entry that
/// only it made inner; an entry's written path decides without them. Records
/// are read only from a `.git` that is a real directory (`<root>/worktrees`
/// only in a root that holds no `.git`: a bare repository's, all of it the
/// owner's).
///
/// A claim that cannot be read is not one that is absent: only "not found"
/// says that a root has no `.git`, or a repository no worktrees. Any other
/// error (the caller owns the root, and can `chmod 000` it) leaves the
/// territory unknown, and every other entry admits nothing until it is known.
/// So a caller can switch 5w off for the whole list; the alternative is to run
/// in a repository nobody listed.
///
/// No process runs: all of it is read from the filesystem.
fn listed(file: &Path) -> Res<Listed> {
    let found = entries(file)?;
    let terr: Vec<Territory> = found.iter().map(territory).collect();
    let mut out = Listed {
        admitted: Vec::new(),
        inner: Vec::new(),
        ambiguous: Vec::new(),
    };
    for e in &found {
        if e.ambiguous {
            out.ambiguous
                .push((e.root.clone().unwrap_or_default(), e.entry.clone()));
        }
        let Some(g) = &e.g else {
            continue;
        };
        // Inside one entry and through another: inside is the plainer reason.
        let (mut inside, mut through_it, mut unknown) = (Vec::new(), Vec::new(), Vec::new());
        for (o, t) in found.iter().zip(&terr).filter(|(o, _)| !same(o, e)) {
            let (to, why) = if t.paths.iter().any(|t| under(e, t)) {
                (&mut inside, Why::Inside)
            } else if t.paths.iter().any(|t| through(e, t)) {
                (&mut through_it, Why::Through)
            } else if let Some(what) = &t.unknown {
                (&mut unknown, Why::Unknown(what.clone()))
            } else {
                continue;
            };
            to.push(Inner {
                g: g.clone(),
                entry: e.entry.clone(),
                outer: o.written.clone(),
                outer_root: o.root.clone().unwrap_or(o.written.clone()),
                why,
            });
        }
        if inside.is_empty() && through_it.is_empty() && unknown.is_empty() {
            out.admitted.push(Admitted {
                g: g.clone(),
                entry: e.entry.clone(),
                steps: e.steps.clone(),
            });
        }
        out.inner.extend(inside);
        out.inner.extend(through_it);
        out.inner.extend(unknown);
    }
    Ok(out)
}

/// The allowlist's lines, read; each judged against the others by `listed`.
fn entries(file: &Path) -> Res<Vec<Entry>> {
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("{}: {e}", esc_text(&file.display().to_string())))?;
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut found: Vec<Entry> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let entry = match (line.strip_prefix('~'), &home) {
            (Some(""), Some(h)) => h.clone(),
            (Some(rest), Some(h)) if rest.starts_with('/') => h.join(&rest[1..]),
            _ => PathBuf::from(line),
        };
        if !entry.is_absolute() {
            continue;
        }
        let entry = lexical(&entry);
        let spelled_git = entry.file_name().is_some_and(|n| n == ".git");
        let written = if spelled_git {
            entry.parent().unwrap_or(&entry).to_path_buf()
        } else {
            entry.clone()
        };
        let (root, unread) = match real(&written) {
            Ok(root) => (root, None),
            Err(e) => (None, Some(unreadable(&written, &e))),
        };
        let (steps, end) = walk(&written);
        let (mut g, mut ambiguous) = (None, false);
        if let Some(root) = &root {
            let dotgit = root.join(".git");
            match dotgit.symlink_metadata() {
                Ok(_) if is_git_dir(root) => ambiguous = true,
                Ok(m) if m.is_dir() => g = Some(dotgit),
                Ok(_) => {}
                Err(_) if !spelled_git && is_git_dir(root) => g = Some(root.clone()),
                Err(_) => {}
            }
        }
        // Steps that do not lead where the real path does were not all seen.
        if end != root {
            g = None;
        }
        found.push(Entry {
            entry,
            written,
            root,
            unread,
            steps,
            g,
            ambiguous,
        });
    }
    Ok(found)
}

/// Whether two entries name one repository: the same root as written, or
/// the same real one.
fn same(a: &Entry, b: &Entry) -> bool {
    a.written == b.written || (a.root.is_some() && a.root == b.root)
}

/// Whether entry `e`, as written or by its real path, lies under `t`.
fn under(e: &Entry, t: &Path) -> bool {
    e.written.starts_with(t) || e.root.as_ref().is_some_and(|r| r.starts_with(t))
}

/// Whether a step entry `e` takes to its real path lies under `t`.
fn through(e: &Entry, t: &Path) -> bool {
    e.steps.iter().any(|s| s.starts_with(t))
}

/// Why `p`, a path of the owner's, cannot be taken to name `to`, the real path it was
/// seen to lead to, and what the owner does about it: while it is followed (`walk`), a
/// step lies in what a listed repository's sessions write, so one could have swapped it
/// for a symlink; or that cannot be told, or it leads elsewhere by now. `None` when
/// neither. A listed root is no such step for its own sake, nor its `.git` (a repository
/// with no checkout is named by it): who writes in the root cannot replace it, and a
/// `.git` that is a link is none of an entry's (`Entry::g`). A recorded worktree or a
/// worktree root is one: who writes beside it can.
pub fn swappable(p: &Path, to: &Path) -> Res<Option<String>> {
    let Some(file) = hardened() else {
        return Ok(None);
    };
    let shown = |p: &Path| esc_text(&p.display().to_string());
    let (steps, end) = walk(p);
    if end.as_deref() != Some(to) {
        return Ok(Some(format!(
            "{} does not lead to {} now, as it did a moment ago; the owner checks which repository was meant",
            shown(p),
            shown(to)
        )));
    }
    let mut unknown = None;
    for e in entries(&file)? {
        let terr = territory(&e);
        let own = |t: &PathBuf| *t == e.written || Some(t) == e.root.as_ref();
        // Only where the walk ended in it: passed through, it was a link then.
        let git = e.g.as_ref().filter(|g| Some(*g) == end.as_ref());
        let inside = |s: &PathBuf| {
            terr.paths
                .iter()
                .any(|t| s.starts_with(t) && !(own(t) && (s == t || Some(s) == git)))
        };
        let outer = shown(&e.written);
        if steps.iter().any(inside) {
            return Ok(Some(format!(
                "{} runs through {outer}, a listed repository's checkout or worktrees, where a session can swap it for a link to another; the owner checks which repository was meant, and names it by a path outside those",
                shown(p)
            )));
        }
        if let Some(what) = terr.unknown {
            unknown.get_or_insert(format!(
                "5w cannot tell whether {} runs through the worktrees of {outer}: it cannot read {what}; the owner makes that readable",
                shown(p)
            ));
        }
    }
    Ok(unknown)
}

/// Every path passed through in following the absolute `p`, a component at a
/// time as the kernel does, and where it ends: `None` when something on the way
/// is missing or unreadable, or past 40 symlinks, the kernel's limit. Whoever
/// can write one of these paths can choose the end. A step is a component by
/// its real parent (a symlink's own path, and a directory a later `..` leaves
/// again), and at each symlink the path still to follow, as its target spells
/// it.
fn walk(p: &Path) -> (Vec<PathBuf>, Option<PathBuf>) {
    use std::path::Component;
    let mut steps = vec![p.to_path_buf()];
    let mut at = PathBuf::from("/");
    let mut rest = p.to_path_buf();
    let mut links = 0;
    loop {
        let mut it = rest.components();
        let next = match it.next() {
            None => return (steps, Some(at)),
            Some(Component::Normal(n)) => at.join(n),
            Some(Component::ParentDir) => {
                at.pop();
                rest = it.as_path().to_path_buf();
                continue;
            }
            Some(Component::CurDir) => {
                rest = it.as_path().to_path_buf();
                continue;
            }
            Some(_) => {
                at = PathBuf::from("/");
                rest = it.as_path().to_path_buf();
                continue;
            }
        };
        steps.push(next.clone());
        if is_link(&next) {
            links += 1;
            let Some(target) = std::fs::read_link(&next).ok().filter(|_| links <= 40) else {
                return (steps, None);
            };
            rest = target.join(it.as_path());
            steps.push(at.join(&rest));
        } else {
            // Real already, but for the case of its name where that is ignored.
            let Ok(real) = std::fs::canonicalize(&next) else {
                return (steps, None);
            };
            at = real;
            rest = it.as_path().to_path_buf();
        }
    }
}

/// The default worktree root of a checkout at `root`, `../.<repo>`, and the one it
/// was before (#274), `../<repo>-wt`, which a repository with worktrees there keeps
/// (`Repo::wt_root_named`). The second for both where a hidden directory of that name
/// means something to other programs, which would run or read what a branch puts there:
/// anything in the home directory (`~/config` would give `~/.config`), and a repository
/// called `git`. Also for a name that starts with a dot.
pub fn default_wt_roots(root: &Path) -> Option<[PathBuf; 2]> {
    use std::os::unix::ffi::OsStrExt;
    let name = root.file_name()?;
    let beside = root.parent()?;
    let mut old = name.to_os_string();
    old.push("-wt");
    let mut new = std::ffi::OsString::from(".");
    new.push(name);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let in_home = home.filter(|h| h.is_absolute()).is_some_and(|h| {
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or(lexical(p));
        real(&h) == real(beside)
    });
    if in_home || name.eq_ignore_ascii_case("git") || name.as_bytes().starts_with(b".") {
        new.clone_from(&old);
    }
    Some([beside.join(new), beside.join(old)])
}

/// The real path of `p`, `None` when nothing is there: any other error is not
/// an answer.
fn real(p: &Path) -> std::io::Result<Option<PathBuf>> {
    absent(std::fs::canonicalize(p))
}

/// `r`, with "not found" for `None`.
fn absent<T>(r: std::io::Result<T>) -> std::io::Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn unreadable(p: &Path, e: &std::io::Error) -> String {
    esc_text(&format!("{} ({e})", p.display()))
}

struct Territory {
    paths: Vec<PathBuf>,
    /// There may be more than `paths`: the first thing that could not be read.
    unknown: Option<String>,
}

/// An entry's territory (`listed`): where whoever writes the checkout and its
/// worktrees writes. Read from the entry's paths, the environment and a listed
/// `.git` only.
fn territory(e: &Entry) -> Territory {
    let base = e.root.clone().unwrap_or(e.written.clone());
    let mut t = vec![e.written.clone(), base.clone()];
    let mut unknown = e.unread.clone();
    let mut fail = |p: &Path, err: std::io::Error| {
        unknown.get_or_insert_with(|| unreadable(p, &err));
    };
    let dotgit = base.join(".git");
    let records = match absent(dotgit.symlink_metadata()) {
        Ok(Some(m)) => m.is_dir().then_some(dotgit),
        Ok(None) => is_git_dir(&base).then(|| base.clone()),
        Err(err) => {
            fail(&dotgit, err);
            None
        }
    };
    let mut claims = Vec::new();
    if let Some(records) = records.map(|r| r.join("worktrees")) {
        match absent(std::fs::read_dir(&records)) {
            Ok(rd) => {
                for w in rd.into_iter().flatten() {
                    match w {
                        // A stray file is no record.
                        Ok(w) if w.file_type().is_ok_and(|t| t.is_file()) => {}
                        Ok(w) => match worktree_record(&w.path()) {
                            Ok(top) => claims.extend(top),
                            Err(err) => fail(&w.path().join("gitdir"), err),
                        },
                        Err(err) => fail(&records, err),
                    }
                }
            }
            Err(err) => fail(&records, err),
        }
    }
    for r in [&base, &e.written] {
        if let Some(v) =
            std::env::var_os("FIVEW_WT_ROOT").filter(|v| !v.to_string_lossy().trim().is_empty())
        {
            claims.push(lexical(&r.join(v)));
        }
        claims.extend(default_wt_roots(r).into_iter().flatten());
    }
    // As spelled, and where that leads now.
    for c in claims {
        match real(&c) {
            Ok(at) => t.extend(at),
            // Below what is now a file there is nothing, as below nothing.
            Err(err) if err.kind() == std::io::ErrorKind::NotADirectory => {}
            Err(err) => fail(&c, err),
        }
        t.push(lexical(&c));
    }
    Territory { paths: t, unknown }
}

/// The directory a linked worktree's git directory `gd` records, as spelled
/// there; `None` when `gd` holds no record (git skips it too). Bytes, since a
/// path need not be UTF-8, and only from a regular file: a FIFO would hang.
fn worktree_record(gd: &Path) -> std::io::Result<Option<PathBuf>> {
    use std::os::unix::ffi::OsStrExt;
    let Some(s) = gitdir_line(gd)? else {
        return Ok(None);
    };
    // Empty or cut short, which git skips: where the worktree is, nothing says.
    if !s.ends_with(b"/.git") {
        return Err(std::io::Error::other("names no worktree"));
    }
    let link = gd.join(std::ffi::OsStr::from_bytes(&s));
    Ok(link.parent().map(Path::to_path_buf))
}

/// The bytes of `gd`'s `gitdir` file, trailing newlines off; `None` when it has none.
fn gitdir_line(gd: &Path) -> std::io::Result<Option<Vec<u8>>> {
    let p = gd.join("gitdir");
    match absent(std::fs::metadata(&p))? {
        Some(m) if m.is_file() => {}
        Some(_) => return Err(std::io::Error::other("not a regular file")),
        None => return Ok(None),
    }
    let Some(mut s) = absent(std::fs::read(&p))? else {
        return Ok(None);
    };
    while s.last().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
        s.pop();
    }
    Ok(Some(s))
}

/// A `git config --get` run in the admitted repository: its value, `None`
/// when it is not set (exit 1). Any other status — git could not read the
/// file, or the value (128) — is refused, not taken for unset. Stderr does
/// not decide: a warning beside an unset key must not refuse the repository.
fn config_out(mut c: Command, at: &Path) -> Res<Option<std::ffi::OsString>> {
    use std::os::unix::ffi::OsStringExt;
    let o = c
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    let err = String::from_utf8_lossy(&o.stderr);
    match o.status.code() {
        Some(0) => {
            let mut v = o.stdout;
            while v.last().is_some_and(|b| *b == b'\n') {
                v.pop();
            }
            Ok(Some(std::ffi::OsString::from_vec(v)))
        }
        Some(1) => Ok(None),
        _ => Err(format!(
            "git cannot read {}: {}; the owner fixes it there",
            esc_text(&at.display().to_string()),
            esc_text(crate::util::one_line(&err).trim())
        )),
    }
}

/// Doctor's notes, run in a listed repository: each entry of the allowlist
/// that lies inside it or passes through it, or may since its worktrees cannot
/// be read, and so admits nothing (`listed`); and each that lies under
/// `wt_root`, or passes through it, the root this repository's worktrees go
/// in, which 5w cannot see when admitting without reading every listed
/// repository's config.
pub fn inner_entry_notes(wt_roots: &[PathBuf]) -> Vec<String> {
    let (Some(file), Ok(c)) = (hardened(), ctx()) else {
        return Vec::new();
    };
    let Ok(l) = listed(&file) else {
        return Vec::new();
    };
    let shown = |p: &Path| esc_text(&p.display().to_string());
    let here = |p: &Path| c.common == p.join(".git") || c.common == *p;
    let mut notes: Vec<String> = Vec::new();
    for i in l.inner.iter().filter(|i| here(&i.outer_root)) {
        let (how, fix) = match &i.why {
            Why::Inside => ("lies inside", "move that repository out of here"),
            Why::Through => ("passes through", "list a path that does not"),
            Why::Unknown(_) => {
                notes.push(refused_inner(i, &file));
                continue;
            }
        };
        notes.push(format!(
            "{} in {} {how} this checkout, its worktrees or its worktree root, which the caller writes, so it admits nothing; {fix}",
            shown(&i.entry),
            shown(&file),
        ));
    }
    let roots: Vec<PathBuf> = wt_roots
        .iter()
        .flat_map(|r| [lexical(r), std::fs::canonicalize(r).unwrap_or(r.clone())])
        .collect();
    let within = |p: &Path| roots.iter().any(|r| p.starts_with(r));
    for a in l.admitted.iter().filter(|a| a.g != c.common) {
        let (how, fix) = if within(&a.entry) || within(&a.g) {
            ("lies inside", "move that repository out of here")
        } else if a.steps.iter().any(|s| within(s)) {
            ("passes through", "list a path that does not")
        } else {
            continue;
        };
        notes.push(format!(
            "{} in {} {how} this repository's worktree root, which the caller writes; {fix} or unlist it",
            shown(&a.entry),
            shown(&file)
        ));
    }
    // The repository listed twice is one outer entry here.
    let mut seen = std::collections::HashSet::new();
    notes.retain(|n| seen.insert(n.clone()));
    notes
}

/// The longest gitfile git reads.
const GITFILE_MAX: u64 = 1 << 20;

/// The path a gitfile names, as git reads it: the whole file after
/// `gitdir: `, trailing newlines off; `None` when it does not start so. Over
/// 1 MB, as git refuses, it is refused, and no more than that is read.
pub fn gitfile(p: &Path) -> Res<Option<PathBuf>> {
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    let shown = || esc_text(&p.display().to_string());
    let mut buf = Vec::new();
    std::fs::File::open(p)
        .and_then(|f| f.take(GITFILE_MAX + 1).read_to_end(&mut buf))
        .map_err(|e| format!("{}: {}", shown(), esc_text(&e.to_string())))?;
    if buf.len() as u64 > GITFILE_MAX {
        return Err(format!(
            "{} is over 1 MB, too large to be a gitfile; remove it",
            shown()
        ));
    }
    // Bytes: git writes a path that is not UTF-8 as it is.
    Ok(buf.strip_prefix(b"gitdir: ").map(|p| {
        let end = p.iter().rposition(|b| !matches!(b, b'\n' | b'\r'));
        PathBuf::from(std::ffi::OsStr::from_bytes(&p[..end.map_or(0, |i| i + 1)]))
    }))
}

/// The path a linked worktree's git directory `gd` keeps in its file `name`
/// (`gitdir`, `commondir`): absolute, or relative to `gd`.
fn linked(gd: &Path, name: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let s = std::fs::read(gd.join(name)).ok()?;
    let end = s.iter().rposition(|b| !matches!(b, b'\n' | b'\r'));
    let s = &s[..end.map_or(0, |i| i + 1)];
    Some(gd.join(std::ffi::OsStr::from_bytes(s)))
}

/// Whether `d` looks like a git directory to git: `HEAD`, `objects`, `refs`.
fn is_git_dir(d: &Path) -> bool {
    d.join("HEAD").is_file() && d.join("objects").is_dir() && d.join("refs").is_dir()
}

/// The common directory a linked worktree's git directory `gd` belongs to:
/// one of `listed`, `gd` being `<it>/worktrees/<id>` and its `commondir`
/// naming it. Read from files only.
fn listed_common(gd: &Path, listed: &[PathBuf]) -> Option<PathBuf> {
    let common = gd.parent()?.parent()?;
    if gd.parent()?.file_name()? != "worktrees" || !listed.iter().any(|l| l == common) {
        return None;
    }
    let named = linked(gd, "commondir")?;
    (std::fs::canonicalize(named).ok()?.as_path() == common).then(|| common.to_path_buf())
}

/// `discover` while the allowlist exists, by reading files only: no git
/// process runs before the repository is admitted. From the real current
/// directory up, as git looks: the first directory holding a `.git`, or that
/// is a git directory itself, is the one. Admitted are a listed checkout
/// whose `.git` is a directory, a linked worktree of one (its gitfile naming
/// `<listed>/worktrees/<id>`, whose `gitdir` names that gitfile back), and,
/// from inside a git directory, a listed one or a linked worktree's of one.
/// A repository nested in a listed checkout is found first, and is not it.
fn discover_listed(file: &Path) -> Result<Ctx, String> {
    let shown = |p: &Path| esc_text(&p.display().to_string());
    let Listed {
        admitted,
        inner,
        ambiguous,
    } = listed(file)?;
    let listed: Vec<PathBuf> = admitted.into_iter().map(|a| a.g).collect();
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let cwd = std::fs::canonicalize(&cwd).map_err(|e| format!("{}: {e}", shown(&cwd)))?;
    let both = |d: &Path| {
        ambiguous
            .iter()
            .find(|(r, _)| r == d || r.join(".git") == d)
            .map(|(_, entry)| {
                format!(
                    "{} is in {} but is both a checkout and a git directory (it holds .git, and HEAD, objects and refs), so it admits nothing; the owner removes whichever does not belong",
                    shown(entry),
                    shown(file)
                )
            })
    };
    let not_in = |g: &Path| {
        if let Some(why) = both(g) {
            return why;
        }
        if let Some(i) = inner.iter().find(|i| i.g == *g) {
            return refused_inner(i, file);
        }
        let g = g
            .file_name()
            .is_some_and(|n| n == ".git")
            .then(|| g.parent())
            .flatten()
            .unwrap_or(g);
        format!(
            "{} is not in {}; the owner adds it there (a path a line) for 5w to run in it",
            shown(g),
            shown(file)
        )
    };
    for d in cwd.ancestors() {
        if let Some(why) = both(d) {
            return Err(why);
        }
        let dotgit = d.join(".git");
        let common = match dotgit.symlink_metadata() {
            Ok(m) if m.is_dir() => {
                if !listed.contains(&dotgit) {
                    return Err(not_in(&dotgit));
                }
                dotgit
            }
            Ok(m) if m.is_file() => {
                let named = gitfile(&dotgit)?
                    .map(|p| d.join(p))
                    .ok_or_else(|| {
                        format!(
                            "{} is not a gitfile (no `gitdir: ` at its start); 5w does not run here while {} exists: remove it, or in a worktree run `git worktree repair` from its repository's checkout",
                            shown(&dotgit),
                            shown(file)
                        )
                    })?;
                let gd = std::fs::canonicalize(&named).ok();
                // A worktree of an entry that admits nothing: say why.
                let refused: Vec<PathBuf> = inner.iter().map(|i| i.g.clone()).collect();
                if let Some(c) = gd.as_ref().and_then(|gd| listed_common(gd, &refused))
                    && !listed.contains(&c)
                {
                    return Err(not_in(&c));
                }
                let Some((gd, common)) =
                    gd.and_then(|gd| listed_common(&gd, &listed).map(|c| (gd, c)))
                else {
                    return Err(format!(
                        "{} names {}, not a linked worktree of a repository in {}; 5w runs in a listed checkout that holds its .git directory, or in a worktree of one",
                        shown(&dotgit),
                        shown(&named),
                        shown(file)
                    ));
                };
                let back = linked(&gd, "gitdir").and_then(|p| std::fs::canonicalize(p).ok());
                if back.as_ref() != Some(&dotgit) {
                    return Err(format!(
                        "{} does not name {} back; `git worktree repair` if you moved it",
                        shown(&gd.join("gitdir")),
                        shown(&dotgit)
                    ));
                }
                common
            }
            Ok(m) if m.file_type().is_symlink() => {
                return Err(format!(
                    "{} is a symlink, which 5w does not follow while {} exists; the owner moves the git directory it names into its place",
                    shown(&dotgit),
                    shown(file)
                ));
            }
            Ok(m) => {
                use std::os::unix::fs::FileTypeExt;
                let t = m.file_type();
                let kind = if t.is_fifo() {
                    "FIFO"
                } else if t.is_socket() {
                    "socket"
                } else {
                    "device"
                };
                return Err(format!(
                    "{} is a {kind}, not a git directory or gitfile; 5w does not run here while {} exists: remove it",
                    shown(&dotgit),
                    shown(file)
                ));
            }
            // Inside a git directory, as a server's hooks run: a listed one.
            // A linked worktree's has no objects of its own, so the walk goes
            // on to its common directory, as `locate` would answer for anyway.
            Err(_) if is_git_dir(d) => {
                if !listed.iter().any(|l| l == d) {
                    return Err(not_in(d));
                }
                d.to_path_buf()
            }
            Err(_) => continue,
        };
        if common.join("commondir").symlink_metadata().is_ok() {
            return Err(format!(
                "{} makes git read another repository's config; remove it",
                shown(&common.join("commondir"))
            ));
        }
        // Read as config by git once `extensions.worktreeConfig` is on, and a
        // file a sandbox that protects `.git/config` may still let the caller
        // create: 5w cannot ask git whether the extension is on without git
        // reading it.
        let wc = common.join("config.worktree");
        // An empty regular file is no config: a sandbox that protects the
        // path mounts an empty stub over it, which leaves one on the disk.
        // Anything else is refused, its content unparsed.
        if wc
            .symlink_metadata()
            .is_ok_and(|m| !(m.is_file() && m.len() == 0))
        {
            return Err(format!(
                "{} is config git may read for the main worktree, and not one 5w trusts while {} exists; the owner moves any setting it keeps into .git/config and empties or removes it",
                shown(&wc),
                shown(file)
            ));
        }
        // Any git call, one that only reads config too, waits on a FIFO at
        // HEAD.
        planted_in(&common, false)?;
        // Admitted: from here git may read its config.
        let get = |key: &str, bool: bool| {
            let mut c = git_cmd();
            let mut flag = std::ffi::OsString::from("--git-dir=");
            flag.push(&common);
            c.arg(flag);
            for k in SCOPE {
                c.env_remove(k);
            }
            c.current_dir(&common).stdin(Stdio::null()).arg("config");
            if bool {
                c.arg("--type=bool");
            }
            c.args(["--get", key]);
            config_out(c, &common.join("config"))
        };
        let bare = get("core.bare", true)?.is_some_and(|v| v == "true");
        // git takes the main work tree from here when it is set: refused, as
        // without the allowlist, unless it is the checkout that holds `.git`.
        if let Some(wt) = get("core.worktree", false)? {
            let checkout = common.parent().filter(|_| common.ends_with(".git"));
            let at = std::fs::canonicalize(common.join(&wt)).ok();
            if checkout.is_none() || at.as_deref() != checkout {
                return Err(format!(
                    "{}/config sets core.worktree to {}, not the checkout that holds it; 5w runs in a checkout that holds its .git: the owner runs `git config --unset core.worktree` there",
                    shown(&common),
                    esc_text(&wt.to_string_lossy())
                ));
            }
        }
        return Ok(Ctx { common, bare });
    }
    Err("not inside a git repository".into())
}

/// `p` with `.` and `..` taken out by name, as git writes a relative path.
pub fn lexical(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// Whether `p` is a symlink itself — not what it points at.
fn is_link(p: &Path) -> bool {
    p.symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
}

/// Every worktree the common directory records: the main one, unless the
/// repository is bare, and each `<common>/worktrees/<id>` whose `gitdir` file
/// names a directory that is there.
///
/// A recorded path is the real one (git records it so), and the worktree is
/// that directory only while it still is: a path that now leads through a
/// symlink — a worktree directory, or the worktree root, swapped for one —
/// would have every call run in wherever it points, so such an entry is kept
/// only to refuse it. The worktree's own `.git` must be a gitfile linking back
/// to the same git directory: a check, never where the git directory is read
/// from.
fn read_trees(c: &Ctx) -> Vec<Tree> {
    let mut v = Vec::new();
    if !c.bare
        && let Some(main) = c.common.parent()
    {
        v.push(Tree {
            top: main.to_path_buf(),
            git_dir: c.common.clone(),
            bad: None,
        });
    }
    let Ok(rd) = std::fs::read_dir(c.common.join("worktrees")) else {
        return v;
    };
    for e in rd.flatten() {
        let gd = e.path();
        // Absolute, or relative to the worktree's git directory
        // (`worktree.useRelativePaths`); it names the worktree's `.git`.
        let Some(link) = linked(&gd, "gitdir").map(|l| lexical(&l)) else {
            continue;
        };
        let Some(top) = link.parent().map(Path::to_path_buf) else {
            continue;
        };
        let Ok(real) = std::fs::canonicalize(&top) else {
            continue; // gone: git calls it prunable
        };
        let bad = if real != top {
            Some(format!(
                "{} leads through a symlink; `git worktree repair` if you moved it, otherwise remove the symlink and `git worktree prune`",
                top.display()
            ))
        } else if !links_back(&top, &gd) {
            Some(format!(
                "{}/.git does not link back to {}; restore it, or remove the worktree by hand",
                top.display(),
                gd.display()
            ))
        } else {
            None
        };
        v.push(Tree {
            top,
            git_dir: gd,
            bad,
        });
    }
    // Two records of one directory: which git directory a call there answers
    // for would be a guess.
    for i in 0..v.len() {
        if v.iter().filter(|t| t.top == v[i].top).count() > 1 && v[i].git_dir != c.common {
            v[i].bad = Some(format!(
                "{} is recorded by two worktrees; remove one by hand",
                v[i].top.display()
            ));
        }
    }
    v
}

/// Whether `<top>/.git` is a gitfile (not a symlink) naming `git_dir`.
fn links_back(top: &Path, git_dir: &Path) -> bool {
    let dotgit = top.join(".git");
    if !dotgit.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Some(named) = gitfile(&dotgit).ok().flatten() else {
        return false;
    };
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    real(&top.join(named)).is_some_and(|n| Some(n) == real(git_dir))
}

/// A symlink on the way to `dir` that whoever writes the checkouts could have
/// planted: one inside a worktree, or one standing in a directory that holds
/// worktrees (the worktree root). Followed, it would have a call meant for one
/// worktree run in another, or outside the repository altogether. Symlinks
/// elsewhere on the way — the owner's own — are followed.
fn planted_link(abs: &Path, trees: &[Tree], common: &Path) -> Option<PathBuf> {
    let roots: Vec<&Path> = trees
        .iter()
        .filter(|t| t.git_dir != common)
        .filter_map(|t| t.top.parent())
        .collect();
    let mut ancestors: Vec<&Path> = abs.ancestors().collect();
    ancestors.reverse();
    ancestors.into_iter().find_map(|p| {
        if !is_link(p) {
            return None;
        }
        let parent = std::fs::canonicalize(p.parent()?).ok()?;
        let guarded =
            trees.iter().any(|t| parent.starts_with(&t.top)) || roots.iter().any(|r| parent == *r);
        guarded.then(|| p.to_path_buf())
    })
}

/// The worktree holding `p` most closely, a sound one before a refused one
/// recorded at the same path.
fn holding<'a>(trees: &'a [Tree], p: &Path) -> Option<&'a Tree> {
    trees
        .iter()
        .filter(|t| p.starts_with(&t.top))
        .max_by_key(|t| (t.top.components().count(), t.bad.is_none()))
}

/// The git directory and work tree a call in `dir` answers for: the worktree
/// whose path holds `dir` most closely, or, inside the common directory, that
/// directory alone. Refused when `dir` is, or leads through, a worktree that
/// is not what git recorded (`read_trees`), or a symlink planted where
/// worktrees are (`planted_link`).
fn locate(dir: &Path) -> Res<Loc> {
    let c = ctx()?;
    let named = lexical(&if dir.is_absolute() {
        dir.to_path_buf()
    } else {
        std::env::current_dir()
            .map_err(|e| e.to_string())?
            .join(dir)
    });
    let d = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let at = |git_dir: PathBuf, work_tree: Option<PathBuf>| Loc {
        cwd: dir.to_path_buf(),
        git_dir,
        work_tree,
    };
    let mut trees = TREES.lock().unwrap_or_else(|e| e.into_inner());
    for fresh in [false, true] {
        if fresh || trees.is_empty() {
            *trees = read_trees(c);
        }
        // By the path as named first: one naming a worktree that a symlink
        // now stands in for is refused, wherever the symlink leads.
        for p in [&named, &d] {
            if let Some(Tree { bad: Some(why), .. }) = holding(&trees, p) {
                return Err(why.clone());
            }
        }
        if let Some(p) = planted_link(&named, &trees, &c.common) {
            return Err(format!(
                "{} is a symlink in a worktree or the worktree root, which 5w does not follow; replace it with a directory",
                p.display()
            ));
        }
        if d.starts_with(&c.common) {
            return Ok(at(c.common.clone(), None));
        }
        if let Some(t) = holding(&trees, &d) {
            return Ok(at(t.git_dir.clone(), Some(t.top.clone())));
        }
    }
    Err(format!(
        "{} is in no worktree of {}",
        dir.display(),
        c.common.display()
    ))
}

/// A call's work tree, checked again just before git runs there: the table of
/// worktrees is read once a run, and the directories can be swapped meanwhile.
/// Git is handed the path, and resolves it again itself when it starts — a
/// directory cannot be handed over pinned — so a swap in the instant between
/// this check and git's own start still wins.
fn still_there(at: &Loc) -> Res<()> {
    let Some(w) = &at.work_tree else {
        return Ok(());
    };
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    if real(w).as_ref() != Some(w) || !real(&at.cwd).is_some_and(|d| d.starts_with(w)) {
        return Err(format!(
            "{} changed while 5w ran (a symlink now stands in its path); stopped",
            w.display()
        ));
    }
    Ok(())
}

/// `raw` with stdin and stdout as bytes, for content that need not be UTF-8:
/// read lossily, two different invalid bytes would compare equal.
fn raw_bytes(
    dir: &Path,
    args: &[&str],
    env: &[(&str, &str)],
    input: Option<&[u8]>,
) -> Res<(bool, Vec<u8>, String)> {
    raw_at(&locate(dir)?, args, env, input)
}

/// Every git process 5w starts. `submodule.recurse` off, whatever the owner's
/// config says: with it on, a checkout, reset or rebase runs git inside each
/// submodule, in whatever repository that submodule's `.git` names. Set with
/// `-c`, so git hands it on to what it runs, hooks included.
fn git_cmd() -> Command {
    let mut c = Command::new("git");
    c.args(["-c", "submodule.recurse=false"]);
    // A directory `rr-cache` turns rerere on by itself, and a rebase that
    // conflicts then writes the conflict, the caller's text, to files in it
    // whose names the caller can work out and plant links at.
    if hardened().is_some() {
        c.args(["-c", "rerere.enabled=false"]);
        // A rebase or merge starts maintenance, in the background: it rewrites
        // files among the packs, through a link there, after 5w has looked.
        c.args(["-c", "maintenance.auto=false", "-c", "gc.auto=0"]);
        // `log` reads `.mailmap` at the top of the checkout, a FIFO included.
        c.args(["-c", "log.mailmap=false"]);
    }
    for dir in safe_directories() {
        let mut v = std::ffi::OsString::from("safe.directory=");
        v.push(dir);
        c.arg("-c").arg(v);
    }
    if let Some(v) = EVERY_CALL.get() {
        c.args(v);
    }
    harden(&mut c);
    c
}

/// The `safe.directory` values the environment passes git through
/// `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_<n>` / `GIT_CONFIG_VALUE_<n>`, as a
/// sandbox does for a checkout owned by another user. `harden` clears those
/// variables; this one key is handed back on the command line, where git
/// honours it too. It only lets git open a repository, never runs anything,
/// and each value is one argv element after `-c`, so it cannot carry another
/// setting. `GIT_CONFIG_PARAMETERS` is not read for it: its quoting is git's own.
///
/// Read once a run. The count is digits only; the pairs are read from index 0
/// and stop at the first one missing its key or value, so a huge count costs
/// no more than the pairs that are there.
fn safe_directories() -> &'static [std::ffi::OsString] {
    static DIRS: std::sync::OnceLock<Vec<std::ffi::OsString>> = std::sync::OnceLock::new();
    DIRS.get_or_init(|| {
        let n = std::env::var("GIT_CONFIG_COUNT")
            .ok()
            .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..n {
            let (Some(k), Some(v)) = (
                std::env::var_os(format!("GIT_CONFIG_KEY_{i}")),
                std::env::var_os(format!("GIT_CONFIG_VALUE_{i}")),
            ) else {
                break;
            };
            if k.to_str()
                .is_some_and(|k| k.eq_ignore_ascii_case("safe.directory"))
            {
                out.push(v);
            }
        }
        out
    })
}

fn raw_at<S: AsRef<std::ffi::OsStr>>(
    at: &Loc,
    args: &[S],
    env: &[(&str, &str)],
    input: Option<&[u8]>,
) -> Res<(bool, Vec<u8>, String)> {
    let text: Vec<_> = args.iter().map(|a| a.as_ref().to_string_lossy()).collect();
    planted(writes(&text.iter().map(|a| &**a).collect::<Vec<_>>()))?;
    let mut c = command_at(at, args, env);
    c.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    run_at(at, c, input)
}

/// Spawn `c` (from `command_at`) once `at` is checked again, feeding it `input`.
fn run_at(at: &Loc, mut c: Command, input: Option<&[u8]>) -> Res<(bool, Vec<u8>, String)> {
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    still_there(at)?;
    let mut child = c.spawn().map_err(|e| format!("cannot run git: {e}"))?;
    let writer = input.map(|s| {
        let mut stdin = child.stdin.take().expect("piped stdin");
        let s = s.to_owned();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&s);
        })
    });
    let o = child.wait_with_output().map_err(|e| format!("git: {e}"))?;
    if let Some(w) = writer {
        let _ = w.join();
    }
    Ok((
        o.status.success(),
        o.stdout,
        // Only ever carried into a refusal, which is one line.
        crate::util::one_line(&String::from_utf8_lossy(&o.stderr)),
    ))
}

/// The git command for one call at `at`: its git directory and work tree named
/// outright, and the environment cleared of what could point it elsewhere.
fn command_at<S: AsRef<std::ffi::OsStr>>(at: &Loc, args: &[S], env: &[(&str, &str)]) -> Command {
    let mut c = git_cmd();
    let flag = |name: &str, p: &Path| {
        let mut s = std::ffi::OsString::from(name);
        s.push(p);
        s
    };
    c.arg("-C")
        .arg(&at.cwd)
        .arg(flag("--git-dir=", &at.git_dir));
    if let Some(w) = &at.work_tree {
        c.arg(flag("--work-tree=", w));
    }
    c.args(args);
    // Every object is what it is: a replace ref (which can be pushed) must not
    // dress a post-review commit or blob up as the reviewed one, nor a graft
    // rewrite ancestry. The graft file is a path that cannot exist: an existing
    // one, even empty, prints git's deprecation hint on every call.
    c.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null/no-grafts");
    // A merge that meets a submodule looks for commits in it, and git opens it
    // through its `.git`, a file whoever writes the checkout can point at a
    // repository of theirs; one set up as a partial clone would fetch what it
    // misses by running its remote's `uploadpack`. Nothing is fetched behind a
    // call's back here — in this repository's own partial clone either.
    c.env("GIT_NO_LAZY_FETCH", "1");
    // Every call names its git directory and work tree, and git answers for
    // those — not ones the environment names. A hook exports these (git sets
    // GIT_DIR in a linked worktree and GIT_INDEX_FILE for every commit), and
    // inherited by `git -C <another worktree>` they point that call at the
    // hook's gitdir and index: a status reads the wrong index, a checkout kept
    // in step writes it. `check_env` refuses a GIT_DIR naming another repository
    // before anything runs; `lint --staged` hands GIT_INDEX_FILE back explicitly.
    for k in SCOPE {
        c.env_remove(k);
    }
    // `status` and `diff` otherwise rewrite the index to refresh it, through a
    // link planted there: a write `writes` does not count.
    if hardened().is_some() {
        c.env("GIT_OPTIONAL_LOCKS", "0");
    }
    // A pre-receive hook reads the pushed objects from git's quarantine, which
    // git names in these two; outside one they are cleared like the rest.
    if !quarantined() {
        c.env_remove("GIT_OBJECT_DIRECTORY")
            .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES");
    }
    for (k, v) in env {
        c.env(k, v);
    }
    c
}

/// What the environment can point a git call at other than the repository in
/// its directory: the gitdir, worktree, common dir, index and ref namespace.
const SCOPE: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
];

/// What the environment can make git read, run or write other than the
/// repository's own config: config injected by variable or redirected for
/// every `git config` (`GIT_CONFIG`), the directory git loads its helpers from,
/// and the programs it would start for a diff, a transport, a password or an
/// editor. `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` stay: HOME and
/// XDG_CONFIG_HOME name a global config as surely, and they are how a CI or
/// direnv setup hands git an identity or signing settings.
const CODE: [&str; 12] = [
    "GIT_CONFIG",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
    "GIT_EXEC_PATH",
    "GIT_EXTERNAL_DIFF",
    "GIT_SSH",
    "GIT_SSH_COMMAND",
    "GIT_ASKPASS",
    "GIT_EDITOR",
    "GIT_SEQUENCE_EDITOR",
    "GIT_PAGER",
    "GIT_TEMPLATE_DIR",
];

/// Clear `CODE`, every `GIT_CONFIG_KEY_n` / `GIT_CONFIG_VALUE_n`, and every
/// `GIT_TRACE*` (each names a file git appends to) from the environment of a
/// git call. `GIT_CONFIG_PARAMETERS` is what git itself exports to a hook when
/// it was run with `-c`; a hook-invoked 5w loses it too, which costs nothing:
/// every call here names its repository outright and reads that repository's
/// own config files.
fn harden(c: &mut Command) {
    for k in CODE {
        c.env_remove(k);
    }
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy();
        let numbered = |p: &str| {
            k.strip_prefix(p)
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        };
        if numbered("GIT_CONFIG_KEY_")
            || numbered("GIT_CONFIG_VALUE_")
            || k.starts_with("GIT_TRACE")
        {
            c.env_remove(&*k);
        }
    }
}

/// Inside receive-pack's quarantine: GIT_OBJECT_DIRECTORY is the path git says
/// holds the objects being pushed, a directory inside the repository's own
/// object store, which git names as the alternate.
fn quarantined() -> bool {
    let (Some(q), Some(o), Some(alt)) = (
        std::env::var_os("GIT_QUARANTINE_PATH"),
        std::env::var_os("GIT_OBJECT_DIRECTORY"),
        std::env::var_os("GIT_ALTERNATE_OBJECT_DIRECTORIES"),
    ) else {
        return false;
    };
    if q != o {
        return false;
    }
    let canon = |p: &Path| std::fs::canonicalize(p).ok();
    let Some(store) = Path::new(&q).parent().and_then(canon) else {
        return false;
    };
    alternates(std::os::unix::ffi::OsStrExt::as_bytes(alt.as_os_str()))
        .iter()
        .any(|a| canon(a).as_ref() == Some(&store))
}

/// GIT_ALTERNATE_OBJECT_DIRECTORIES as git reads it: entries separated by `:`,
/// an entry that starts with `"` C-quoted — as git writes a path holding `:`.
fn alternates(mut s: &[u8]) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let mut out = Vec::new();
    while !s.is_empty() {
        let mut entry = Vec::new();
        if s[0] == b'"' {
            let mut i = 1;
            loop {
                match s.get(i) {
                    None => return out, // unterminated: git ignores the rest too
                    Some(b'"') => {
                        i += 1;
                        break;
                    }
                    Some(b'\\') => {
                        let (byte, len) = match s.get(i + 1) {
                            Some(d @ b'0'..=b'3')
                                if s.get(i + 2).is_some_and(|c| (b'0'..=b'7').contains(c))
                                    && s.get(i + 3).is_some_and(|c| (b'0'..=b'7').contains(c)) =>
                            {
                                (
                                    (d - b'0') << 6 | (s[i + 2] - b'0') << 3 | (s[i + 3] - b'0'),
                                    4,
                                )
                            }
                            Some(b'a') => (7, 2),
                            Some(b'b') => (8, 2),
                            Some(b't') => (b'\t', 2),
                            Some(b'n') => (b'\n', 2),
                            Some(b'v') => (11, 2),
                            Some(b'f') => (12, 2),
                            Some(b'r') => (b'\r', 2),
                            Some(c @ (b'\\' | b'"')) => (*c, 2),
                            _ => return out,
                        };
                        entry.push(byte);
                        i += len;
                    }
                    Some(c) => {
                        entry.push(*c);
                        i += 1;
                    }
                }
            }
            s = &s[i..];
            match s.first() {
                None => {}
                Some(b':') => s = &s[1..],
                Some(_) => return out,
            }
        } else {
            let end = s.iter().position(|&c| c == b':').unwrap_or(s.len());
            entry.extend_from_slice(&s[..end]);
            s = &s[(end + 1).min(s.len())..];
        }
        if !entry.is_empty() {
            out.push(PathBuf::from(std::ffi::OsString::from_vec(entry)));
        }
    }
    out
}

/// Refuse a GIT_DIR, GIT_WORK_TREE or GIT_COMMON_DIR that names another
/// repository or worktree than the directory 5w runs in. One naming the same
/// one — as git sets for a hook — is fine: every call finds it from its path.
pub fn check_env() -> Res<()> {
    let set: Vec<&str> = ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR"]
        .into_iter()
        .filter(|k| std::env::var_os(k).is_some())
        .collect();
    if set.is_empty() {
        return Ok(());
    }
    let refused = || {
        let names: Vec<String> = set
            .iter()
            .map(|k| {
                format!(
                    "{k}={}",
                    std::env::var_os(k).unwrap_or_default().to_string_lossy()
                )
            })
            .collect();
        Err(crate::util::one_line(&format!(
            "{} names another repository or worktree than the one here: unset {}, or run 5w inside it",
            names.join(" "),
            set.join(" ")
        )))
    };
    // Hardened, git is not asked: the probes below have it find a repository
    // from here, reading the config of any it finds. The admitted one is
    // compared by real path instead.
    if hardened().is_some() {
        let c = ctx()?;
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        let at = locate(&cwd)?;
        let real = |p: &Path| std::fs::canonicalize(cwd.join(p)).ok();
        let same = |k: &str, want: Option<&Path>| {
            std::env::var_os(k).is_none_or(|v| {
                want.and_then(real)
                    .is_some_and(|w| real(Path::new(&v)) == Some(w))
            })
        };
        if same("GIT_DIR", Some(&at.git_dir))
            && same("GIT_COMMON_DIR", Some(&c.common))
            && same("GIT_WORK_TREE", at.work_tree.as_deref())
        {
            return Ok(());
        }
        return refused();
    }
    // One rev-parse per side: the gitdir, the common dir, and where the
    // worktree's top is from here (empty in a bare repository).
    let probe = |inherit: bool| {
        let mut c = git_cmd();
        c.args([
            "rev-parse",
            "--path-format=absolute",
            "--absolute-git-dir",
            "--git-common-dir",
            "--show-cdup",
            "--show-prefix",
        ]);
        if !inherit {
            for k in SCOPE {
                c.env_remove(k);
            }
        }
        c.stdin(Stdio::null()).stderr(Stdio::null());
        c.output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| o.stdout)
    };
    let named = probe(true);
    let here = probe(false);
    if named != here {
        return refused();
    }
    Ok(())
}

/// The index `lint --staged` reads: the one the caller names, which during
/// `git commit -a` or `git commit <path>` is git's temporary index of what is
/// being committed.
///
/// None once `5w commit` runs that check itself (`Shut::every_call`): what it
/// commits is the worktree's own index, whatever its caller's environment names.
pub fn caller_index() -> Option<String> {
    if EVERY_CALL.get().is_some() {
        return None;
    }
    std::env::var("GIT_INDEX_FILE")
        .ok()
        .filter(|s| !s.is_empty())
}

/// Run git, trailing newlines trimmed; a non-zero exit is an error carrying stderr.
fn git(dir: &Path, args: &[&str]) -> Res<String> {
    let o = raw(dir, args, &[], None)?;
    if !o.ok {
        return Err(format!("git {}: {}", args.join(" "), o.stderr.trim()));
    }
    Ok(o.stdout.trim_end_matches('\n').to_string())
}

fn opt(dir: &Path, args: &[&str]) -> Option<String> {
    match raw(dir, args, &[], None) {
        Ok(o) if o.ok => Some(o.stdout.trim_end_matches('\n').to_string()),
        _ => None,
    }
}

fn ok(dir: &Path, args: &[&str]) -> bool {
    raw(dir, args, &[], None).map(|o| o.ok).unwrap_or(false)
}

pub fn branch_exists(dir: &Path, b: &str) -> bool {
    ok(
        dir,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("refs/heads/{b}"),
        ],
    )
}

/// The commit `r` names, as a full sha — or None. rev-parse answers `^HEAD`
/// with `^<sha>`, which is not a commit; only a plain sha (SHA-1 or SHA-256) is.
pub fn rev(dir: &Path, r: &str) -> Option<String> {
    opt(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{r}^{{commit}}"),
        ],
    )
    .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// What a `submitted:` or `reviewed:` value names.
#[derive(Debug, PartialEq)]
pub enum Recorded {
    /// The one commit it names, as a full sha.
    Commit(String),
    /// A prefix more than one commit shares.
    Ambiguous,
    /// No commit here has that name.
    Missing,
    /// Not a commit name: not hex, or under 7 digits.
    Invalid,
}

/// Resolve a recorded sha. A full one (40 or 64 hex) is that object; a prefix,
/// as rows written before full shas hold, is looked up among objects only —
/// never as a ref — and names a commit only when exactly one commit has it.
pub fn recorded(dir: &Path, value: &str) -> Recorded {
    let v = value.to_ascii_lowercase();
    if v.len() < 7 || v.len() > 64 || !v.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Recorded::Invalid;
    }
    if matches!(v.len(), 40 | 64) {
        return match rev(dir, &v) {
            Some(c) if c == v => Recorded::Commit(c),
            _ => Recorded::Missing,
        };
    }
    let Some(found) = opt(dir, &["rev-parse", &format!("--disambiguate={v}")]) else {
        return Recorded::Missing;
    };
    let types = if found.is_empty() {
        String::new()
    } else {
        raw(
            dir,
            &["cat-file", "--batch-check=%(objecttype) %(objectname)"],
            &[],
            Some(&format!("{found}\n")),
        )
        .map(|o| o.stdout)
        .unwrap_or_default()
    };
    let commits: Vec<&str> = types
        .lines()
        .filter_map(|l| l.strip_prefix("commit "))
        .collect();
    match commits.as_slice() {
        [] => Recorded::Missing,
        [c] => Recorded::Commit(c.to_string()),
        _ => Recorded::Ambiguous,
    }
}

/// Whether the recorded `value` names exactly the commit `sha`.
pub fn names(dir: &Path, value: &str, sha: &str) -> bool {
    recorded(dir, value) == Recorded::Commit(sha.to_string())
}

pub fn current_branch(dir: &Path) -> Option<String> {
    opt(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]).filter(|s| !s.is_empty())
}

/// The top of every worktree still where git recorded it: no link on the way, and its
/// `.git` names the record back.
pub fn sound_worktrees() -> Res<Vec<PathBuf>> {
    let trees = read_trees(ctx()?).into_iter();
    Ok(trees.filter(|t| t.bad.is_none()).map(|t| t.top).collect())
}

pub struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
    /// Locked, or its directory gone (`prunable`): not ours to remove.
    pub held: bool,
    pub locked: bool,
}

/// The repository's worktrees, the main one first. Paths are the bytes git gives, and
/// a line in one is part of it, not a field of the record.
pub fn worktrees(dir: &Path) -> Res<Vec<Worktree>> {
    let list = ["worktree", "list", "--porcelain", "-z"];
    let failed = |args: &[&str], err: &str| format!("git {}: {}", args.join(" "), err.trim());
    let (ok, out, err) = raw_bytes(dir, &list, &[("LC_ALL", "C")], None)?;
    if ok {
        return Ok(records(&out, 0));
    }
    // Git before 2.36 has no `-z` there. By lines, a path with a newline in it cannot be
    // told from more fields, so it is refused.
    if !err.contains("unknown switch") {
        return Err(failed(&list, &err));
    }
    one_line_paths(&PathBuf::from(common_dir(dir)?))?;
    let (ok, out, err) = raw_bytes(dir, &list[..3], &[], None)?;
    if !ok {
        return Err(failed(&list[..3], &err));
    }
    Ok(records(&out, b'\n'))
}

/// Refuse a linked worktree recorded under `common` at a path with a newline in it, and a
/// record that cannot be read to tell.
fn one_line_paths(common: &Path) -> Res<()> {
    use std::os::unix::ffi::OsStrExt;
    let dir = common.join("worktrees");
    let unread = |p: &Path, e: std::io::Error| {
        format!(
            "cannot read the worktree record {}, and this git cannot list a path with a newline in it — make it readable, or use git 2.36 or later",
            unreadable(p, &e)
        )
    };
    let Some(rd) = absent(std::fs::read_dir(&dir)).map_err(|e| unread(&dir, e))? else {
        return Ok(());
    };
    for e in rd {
        let e = e.map_err(|e| unread(&dir, e))?;
        // A stray file there is no record: git skips it.
        if e.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let gd = e.path();
        let at = gitdir_line(&gd).map_err(|e| unread(&gd.join("gitdir"), e))?;
        let Some(at) = at.filter(|at| at.contains(&b'\n')) else {
            continue;
        };
        let at = at.strip_suffix(b"/.git").unwrap_or(&at);
        return Err(format!(
            "the worktree at {} has a newline in its path, which this git cannot list — move it (`git worktree move`), or `git worktree prune` if it is gone, or use git 2.36 or later",
            crate::util::shell_path(Path::new(std::ffi::OsStr::from_bytes(at)))
        ));
    }
    Ok(())
}

/// `git worktree list --porcelain`'s text, each line of it ended by `end`.
fn records(out: &[u8], end: u8) -> Vec<Worktree> {
    use std::os::unix::ffi::OsStrExt;
    let mut v: Vec<Worktree> = Vec::new();
    for line in out.split(|b| *b == end) {
        if let Some(p) = line.strip_prefix(b"worktree ") {
            v.push(Worktree {
                path: PathBuf::from(std::ffi::OsStr::from_bytes(p)),
                branch: None,
                held: false,
                locked: false,
            });
            continue;
        }
        let Some(w) = v.last_mut() else { continue };
        if let Some(b) = line.strip_prefix(b"branch refs/heads/") {
            w.branch = Some(String::from_utf8_lossy(b).into_owned());
        } else if line == b"locked" || line.starts_with(b"locked ") {
            w.held = true;
            w.locked = true;
        } else if line.starts_with(b"prunable") {
            w.held = true;
        }
    }
    v
}

/// Whether there is a worktree beside the main one: git lists that first, the
/// bare directory itself where the repository is bare. The record of one whose
/// directory is gone is none.
pub fn has_linked_worktree(dir: &Path) -> Res<bool> {
    Ok(worktrees(dir)?.iter().skip(1).any(|w| w.path.exists()))
}

pub fn worktree_of(dir: &Path, branch: &str) -> Res<Option<PathBuf>> {
    Ok(worktrees(dir)?
        .into_iter()
        .find(|w| w.branch.as_deref() == Some(branch))
        .map(|w| w.path))
}

/// Names Claude Code's Bash sandbox protects in the directory a session started in,
/// seen left behind or named in its docs (sandbox-reference.md, errors.md).
const SANDBOXED: [&str; 23] = [
    ".bash_profile",
    ".bashrc",
    ".claude/agents",
    ".claude/commands",
    ".claude/hooks",
    ".claude/launch.json",
    ".claude/loop.md",
    ".claude/output-styles",
    ".claude/routines",
    ".claude/scheduled_tasks.json",
    ".claude/settings.json",
    ".claude/settings.local.json",
    ".claude/skills",
    ".claude/workflows",
    ".gitconfig",
    ".gitmodules",
    ".idea",
    ".mcp.json",
    ".profile",
    ".ripgreprc",
    ".vscode",
    ".zprofile",
    ".zshrc",
];

/// Whether `path` is a placeholder a sandbox left: at a name it protects, an empty
/// plain file of mode 0444, made there to mount over. It holds nothing, so what asks
/// what a worktree would lose passes over it. Never deleted on its own: one a live
/// sandbox uses is part of its write protection.
pub fn placeholder(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    SANDBOXED.iter().any(|n| path.ends_with(n))
        && std::fs::symlink_metadata(path)
            .is_ok_and(|m| m.is_file() && m.len() == 0 && m.permissions().mode() & 0o7777 == 0o444)
}

/// How many placeholders are untracked or ignored in the worktree at `dir`, not those
/// in its submodules.
pub fn placeholders(dir: &Path) -> usize {
    use std::os::unix::ffi::OsStrExt;
    let args = [
        "status",
        "--porcelain",
        "-z",
        "--ignored",
        "--untracked-files=all",
        no_sub_status(dir),
    ];
    let Ok((true, out, _)) = raw_bytes(dir, &args, &[], None) else {
        return 0;
    };
    out.split(|b| *b == 0)
        .filter_map(|e| e.strip_prefix(b"!! ").or_else(|| e.strip_prefix(b"?? ")))
        .filter(|f| placeholder(&dir.join(std::ffi::OsStr::from_bytes(f))))
        .count()
}

/// `2 sandbox placeholders`, or nothing for none.
pub fn say_placeholders(n: usize) -> Option<String> {
    let s = if n == 1 { "" } else { "s" };
    (n > 0).then(|| format!("{n} sandbox placeholder{s}"))
}

/// Any change at all, untracked files included, except an untracked path that is a
/// sandbox's `placeholder`, or a device, FIFO or socket: git can never record one
/// of those. A sandbox mounts `/dev/null` over stub paths (`.mcp.json`, `.bashrc`,
/// …) for the life of a command; the directory lists each as a file, so git reports
/// it untracked. A submodule counts by the commit it has checked out, not by what
/// is uncommitted in it: looking inside one has git run itself there, in whatever
/// repository that `.git` names (`submodules` looks inside them safely).
pub fn dirty(dir: &Path) -> Res<bool> {
    let args = [
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=all",
        no_sub_status(dir),
    ];
    let (ok, out, err) = raw_bytes(dir, &args, &[], None)?;
    if !ok {
        return Err(format!("git {}: {}", args.join(" "), esc_text(err.trim())));
    }
    Ok(recordable_change(&out, dir))
}

/// The paths `dirty` counts, escaped (`esc_bytes`), in git's order.
pub fn dirty_paths(dir: &Path) -> Res<Vec<String>> {
    let args = [
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=all",
        no_sub_status(dir),
    ];
    let (ok, out, err) = raw_bytes(dir, &args, &[], None)?;
    if !ok {
        return Err(format!("git {}: {}", args.join(" "), esc_text(err.trim())));
    }
    Ok(changes(&out, dir).map(esc_bytes).collect())
}

/// Whether `tip` is one of the commits `branch` was itself at: on its
/// first-parent line, not brought in by a merge.
pub fn on_first_parents(dir: &Path, tip: &str, branch: &str) -> bool {
    first_parents(dir, &format!("refs/heads/{branch}")).is_ok_and(|l| l.lines().any(|c| c == tip))
}

/// Whether `status --porcelain -z --untracked-files=all` output, for the work
/// tree `dir`, lists a change git can record. Paths are bytes, as on disk.
fn recordable_change(out: &[u8], dir: &Path) -> bool {
    changes(out, dir).next().is_some()
}

/// The paths of the changes `recordable_change` looks for, as bytes.
fn changes<'a>(out: &'a [u8], dir: &'a Path) -> impl Iterator<Item = &'a [u8]> {
    use std::os::unix::ffi::OsStrExt;
    let mut entries = out.split(|b| *b == 0).filter(|e| !e.is_empty());
    std::iter::from_fn(move || {
        while let Some(e) = entries.next() {
            let (code, path) = e.split_at(e.len().min(3));
            if code.starts_with(b"R") || code.starts_with(b"C") {
                entries.next(); // the path it was renamed or copied from
            }
            let at = dir.join(std::ffi::OsStr::from_bytes(path));
            if !(code == b"?? " && (unrecordable(&at) || placeholder(&at))) {
                return Some(path);
            }
        }
        None
    })
}

/// A device, FIFO or socket, not followed through a symlink.
fn unrecordable(path: &Path) -> bool {
    use std::os::unix::fs::FileTypeExt;
    std::fs::symlink_metadata(path).is_ok_and(|m| {
        let t = m.file_type();
        t.is_char_device() || t.is_block_device() || t.is_fifo() || t.is_socket()
    })
}

/// What keeps git from running itself in a submodule to ask whether its files
/// changed — which it does in the repository the submodule's `.git` names. On
/// the command line, since a submodule's `ignore` in `.gitmodules` overrides
/// config; `all` where the repository asks for it already, which looks at less.
/// Read once a run: a run answers for one repository.
fn no_sub_status(dir: &Path) -> &'static str {
    match diff_ignore_submodules(dir).as_deref() {
        Some("all") => "--ignore-submodules=all",
        _ => "--ignore-submodules=dirty",
    }
}

/// `diff.ignoreSubmodules`, read once a run: a run answers for one repository.
fn diff_ignore_submodules(dir: &Path) -> &'static Option<String> {
    static VALUE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    VALUE.get_or_init(|| config(dir, "diff.ignoreSubmodules"))
}

/// An identity for everything `tip` adds over its merge-base with `base`, the
/// same across a clean rebase and different for any other change.
///
/// Not `git patch-id`: it ignores whitespace, so an indentation change made after
/// review — a semantic change in Python or YAML — would pass as the reviewed one.
/// This hashes the exact diff, as bytes, binary content and modes included, with
/// only the parts a rebase legitimately moves taken out: `index` blob lines and
/// the line numbers in hunk headers. Context lines stay, so a rebase that changed
/// text next to the change reads as different and asks for a fresh look — the
/// safe way to be wrong.
///
/// A line number is replaced, not just dropped: a file can hold the lines a hunk
/// replaces (its context and removed lines) more than once, and the same hunk
/// applied at another copy is another change. The header keeps which copy it
/// applies to, counted from the top of the file it applies to (`copies_above`).
/// That is a position among identical copies, not an identity for a block: after
/// the trunk adds a copy above, the change in the same numbered copy — which
/// `git rebase` may well produce — still reads as the reviewed one. The first
/// copy, the usual case, adds nothing, so ids stay as they were.
///
/// The diff is `diff-tree`, plumbing, with every setting a repository's config,
/// attributes or environment could use to change its output pinned: a textconv
/// driver or `-diff` must not hide content, `diff.context=0` must not drop the
/// context, `diff.ignoreSubmodules` must not drop a gitlink.
pub fn change_id(dir: &Path, base: &str, tip: &str) -> Res<String> {
    let mb = git(dir, &["merge-base", "--end-of-options", base, tip])?;
    let (ok, diff, stderr) = raw_bytes(
        dir,
        &pinned_diff(&[
            "-p",
            "--binary",
            "--full-index",
            "--end-of-options",
            &mb,
            tip,
        ]),
        &PINNED_ENV,
        None,
    )?;
    if !ok {
        return Err(format!("git diff-tree {mb} {tip}: {}", stderr.trim()));
    }
    let lines: Vec<&[u8]> = diff.split_inclusive(|b| *b == b'\n').collect();
    let bad = || format!("git diff-tree {mb} {tip}: a hunk outside its file");

    // Each file's pre-image blob, from `index <old>..<new>[ <mode>]`, and its
    // hunks as (line in the diff, first pre-image line, pre-image length). A
    // gitlink's hunk is a `Subproject commit` line and a new file's is empty:
    // neither has a blob to count copies in. A gitlink's mode is on the `index`
    // line, or, added or deleted, on its own `new file mode` / `deleted file
    // mode` line; its commit is another repository's, rarely here.
    struct File {
        old: Option<String>,
        gitlink: bool,
        hunks: Vec<(usize, usize, usize)>,
    }
    let mut files: Vec<File> = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        if line.starts_with(b"diff --git ") {
            files.push(File {
                old: None,
                gitlink: false,
                hunks: Vec::new(),
            });
        } else if (line.starts_with(b"deleted file mode ")
            || line.starts_with(b"new file mode ")
            || line.starts_with(b"old mode "))
            && line.trim_ascii_end().ends_with(b" 160000")
            && let Some(f) = files.last_mut()
        {
            f.gitlink = true;
        } else if let Some(rest) = line.strip_prefix(b"index ")
            && let Some(f) = files.last_mut()
        {
            let rest = String::from_utf8_lossy(rest);
            let rest = rest.trim_end();
            f.gitlink |= rest.ends_with(" 160000");
            f.old = rest.split("..").next().map(String::from);
        } else if line.starts_with(b"@@ -")
            && let Some(f) = files.last_mut()
        {
            let (start, len) = old_range(line).ok_or_else(bad)?;
            if len > 0 {
                f.hunks.push((n, start, len));
            }
        }
    }
    let mut wanted: Vec<String> = files
        .iter()
        .filter(|f| !f.hunks.is_empty() && !f.gitlink)
        .filter_map(|f| f.old.clone())
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    let blobs = blobs(dir, &wanted)?;
    let mut copies: HashMap<usize, usize> = HashMap::new();
    for f in files.iter().filter(|f| !f.hunks.is_empty() && !f.gitlink) {
        let Some(old) = &f.old else { continue };
        // Missing refuses; an object that is there but not a blob has no lines.
        let Some(blob) = blobs
            .get(old)
            .ok_or_else(|| format!("blob {old} missing: fetch full history"))?
        else {
            continue;
        };
        copies.extend(copies_above(blob, &f.hunks).ok_or_else(bad)?);
    }

    let mut norm = Vec::with_capacity(diff.len());
    for (n, line) in lines.iter().enumerate() {
        if line.starts_with(b"index ") {
            continue;
        }
        if line.starts_with(b"@@ -")
            && let Some(end) = find(&line[3..], b" @@")
        {
            norm.extend_from_slice(b"@@");
            if let Some(k) = copies.get(&n).filter(|k| **k > 0) {
                norm.extend_from_slice(format!("#{k}").as_bytes());
            }
            norm.extend_from_slice(&line[3 + end + 3..]);
            continue;
        }
        norm.extend_from_slice(line);
    }
    let (_, o, _) = raw_bytes(dir, &["hash-object", "--stdin"], &[], Some(&norm))?;
    Ok(String::from_utf8_lossy(&o).trim().to_string())
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// A hunk header's pre-image range: `@@ -<start>[,<len>] +...`.
fn old_range(header: &[u8]) -> Option<(usize, usize)> {
    let range = std::str::from_utf8(header.get(4..)?)
        .ok()?
        .split(' ')
        .next()?;
    Some(match range.split_once(',') {
        Some((s, n)) => (s.parse().ok()?, n.parse().ok()?),
        None => (range.parse().ok()?, 1),
    })
}

/// For each hunk of the file `old`, as (line in the diff, first line, length):
/// how many times the lines it replaces start earlier in `old`, as (line in the
/// diff, count). None when a hunk is not inside the file.
///
/// Linear in the file for each distinct hunk length, not for each hunk: lines
/// are numbered by content, windows of 2^j lines by the numbers of their two
/// halves (doubling), a window of any length by the two overlapping power-of-two
/// windows that cover it, and one pass per length counts the windows the hunks
/// ask about. Exact: no hash of content stands in for the content.
fn copies_above(old: &[u8], hunks: &[(usize, usize, usize)]) -> Option<Vec<(usize, usize)>> {
    let mut text: Vec<&[u8]> = old.split(|b| *b == b'\n').collect();
    if old.ends_with(b"\n") || old.is_empty() {
        text.pop();
    }
    let n = text.len();
    let mut at = Vec::with_capacity(hunks.len());
    for &(line, start, len) in hunks {
        let a = start.checked_sub(1)?;
        if a + len > n {
            return None;
        }
        at.push((a, line, len));
    }
    let longest = at.iter().map(|h| h.2).max().unwrap_or(0);
    // classes[j][i]: the number of the 2^j lines from line i.
    let mut ids: HashMap<&[u8], u32> = HashMap::new();
    let lines: Vec<u32> = text
        .iter()
        .map(|l| {
            let next = ids.len() as u32;
            *ids.entry(l).or_insert(next)
        })
        .collect();
    let mut classes = vec![lines];
    let mut width = 1;
    while width * 2 <= longest {
        let prev = &classes[classes.len() - 1];
        let mut pairs: HashMap<(u32, u32), u32> = HashMap::new();
        let level: Vec<u32> = (0..=n - width * 2)
            .map(|i| {
                let next = pairs.len() as u32;
                *pairs.entry((prev[i], prev[i + width])).or_insert(next)
            })
            .collect();
        classes.push(level);
        width *= 2;
    }
    let class = |a: usize, len: usize| {
        let j = (usize::BITS - 1 - len.leading_zeros()) as usize;
        (classes[j][a], classes[j][a + len - (1 << j)])
    };
    at.sort_unstable_by_key(|h| (h.2, h.0));
    let mut out = Vec::with_capacity(at.len());
    for group in at.chunk_by(|x, y| x.2 == y.2) {
        let len = group[0].2;
        let mut seen: HashMap<(u32, u32), usize> =
            group.iter().map(|h| (class(h.0, len), 0)).collect();
        let mut asks = group.iter().peekable();
        for i in 0..=n - len {
            while let Some((_, line, _)) = asks.next_if(|h| h.0 == i) {
                out.push((*line, seen[&class(i, len)]));
            }
            if let Some(count) = seen.get_mut(&class(i, len)) {
                *count += 1;
            }
        }
    }
    Some(out)
}

/// Each named object that exists, read in one call: its content when it is a
/// blob, None when it is another kind of object.
fn blobs(dir: &Path, names: &[String]) -> Res<HashMap<String, Option<Vec<u8>>>> {
    let blob = |(name, (kind, text))| (name, (kind == "blob").then_some(text));
    Ok(objects(dir, names)?.into_iter().map(blob).collect())
}

/// Each named object that exists, read in one call: its type and its content.
fn objects(dir: &Path, names: &[String]) -> Res<HashMap<String, (String, Vec<u8>)>> {
    let mut found = HashMap::new();
    if names.is_empty() {
        return Ok(found);
    }
    let input: String = names.iter().map(|n| format!("{n}\n")).collect();
    let (ok, out, stderr) = raw_bytes(dir, &["cat-file", "--batch"], &[], Some(input.as_bytes()))?;
    if !ok {
        return Err(format!("git cat-file --batch: {}", stderr.trim()));
    }
    // `<name> <type> <size>\n<content>\n`, or `<name> missing\n`.
    let mut rest = out.as_slice();
    while let Some(nl) = rest.iter().position(|b| *b == b'\n') {
        let head = String::from_utf8_lossy(&rest[..nl]).into_owned();
        rest = &rest[nl + 1..];
        let f: Vec<&str> = head.split(' ').collect();
        let [name, kind, size] = f.as_slice() else {
            continue;
        };
        let size: usize = size
            .parse()
            .map_err(|_| format!("git cat-file --batch: {head}"))?;
        if rest.len() < size + 1 {
            return Err(format!("git cat-file --batch: {name} cut short"));
        }
        found.insert(name.to_string(), (kind.to_string(), rest[..size].to_vec()));
        rest = &rest[size + 1..];
    }
    Ok(found)
}

const PINNED_ENV: [(&str, &str); 2] = [("GIT_DIFF_OPTS", "--unified=3"), ("GIT_EXTERNAL_DIFF", "")];

/// `git diff-tree -r` with the given arguments, and every option config could
/// otherwise set spelled out, for output that depends on the commits alone.
fn pinned_diff<'a>(args: &[&'a str]) -> Vec<&'a str> {
    pinned("diff-tree", args)
}

/// `pinned_diff`'s settings on `cmd`: `diff-tree` between commits, or `diff`
/// where one side is the index, which `diff-tree` cannot read (#136).
fn pinned<'a>(cmd: &'a str, args: &[&'a str]) -> Vec<&'a str> {
    let mut v = vec![
        "-c",
        "core.quotePath=true",
        "-c",
        "diff.suppressBlankEmpty=false",
        "-c",
        "diff.noprefix=false",
        "-c",
        "diff.mnemonicPrefix=false",
        "-c",
        "diff.relative=false",
        "-c",
        "diff.orderFile=",
        "-c",
        "diff.renames=false",
        "-c",
        "diff.ignoreSubmodules=none",
        cmd,
        "-r",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--no-relative",
        "--ignore-submodules=none",
        "--unified=3",
        "--inter-hunk-context=0",
        "--diff-algorithm=myers",
        "--indent-heuristic",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "-O/dev/null",
    ];
    v.extend_from_slice(args);
    v
}

pub fn parent_of(dir: &Path, branch: &str) -> Option<String> {
    opt(
        dir,
        &[
            "config",
            "--end-of-options",
            &format!("git-town-branch.{branch}.parent"),
        ],
    )
    .filter(|s| !s.is_empty())
}

pub fn has_git_town() -> bool {
    // Absent, `git town` is looked up as an alias, in the config of whatever
    // repository git finds: so it runs where it can find none.
    outside_any_repository()
        .args(["town", "--version"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// `git commit-tree`, signed when the repository asks for signed commits.
///
/// Plumbing does not read `commit.gpgsign`, so without this every commit 5w
/// writes — queue changes, squashes — would be the unsigned one in a history
/// that is otherwise signed.
pub fn commit_tree(
    dir: &Path,
    tree: &str,
    parent: &str,
    message: &str,
    env: &[(&str, &str)],
) -> Res<String> {
    commit_tree_parents(dir, tree, &[parent], message, env)
}

/// `commit_tree` for a commit with any number of parents: none for a root, and
/// more than one where a review ref chains onto the event before it and takes
/// the commit under review with it.
pub fn commit_tree_parents(
    dir: &Path,
    tree: &str,
    parents: &[&str],
    message: &str,
    env: &[(&str, &str)],
) -> Res<String> {
    commit_tree_signed(dir, tree, parents, message, env, signs_commits(dir))
}

/// Whether git config asks for signed commits (`commit.gpgsign`), which
/// `commit_tree` follows.
pub fn signs_commits(dir: &Path) -> bool {
    opt(dir, &["config", "--bool", "commit.gpgsign"]).as_deref() == Some("true")
}

/// `commit_tree` that never signs, whatever git config says (`--no-gpg-sign`):
/// for a commit of content 5w's caller wrote, which the owner's key must not
/// vouch for (`5w commit`).
pub fn commit_tree_unsigned(
    dir: &Path,
    tree: &str,
    parents: &[&str],
    message: &str,
) -> Res<String> {
    commit_tree_signed(dir, tree, parents, message, &[], false)
}

fn commit_tree_signed(
    dir: &Path,
    tree: &str,
    parents: &[&str],
    message: &str,
    env: &[(&str, &str)],
    sign: bool,
) -> Res<String> {
    let mut args = vec!["commit-tree".to_string()];
    for p in parents {
        args.push("-p".into());
        args.push((*p).to_string());
    }
    if sign {
        match opt(dir, &["config", "user.signingkey"]).filter(|k| !k.is_empty()) {
            Some(k) => args.push(format!("-S{k}")),
            None => args.push("-S".into()),
        }
    } else {
        args.push("--no-gpg-sign".into());
    }
    args.extend(["-F", "-", "--end-of-options", tree].map(String::from));
    let refs: Vec<&str> = args.iter().map(|a| a.as_str()).collect();
    let o = raw(dir, &refs, env, Some(&format!("{}\n", message.trim_end())))?;
    if !o.ok {
        return Err(format!("git commit-tree: {}", o.stderr.trim()));
    }
    Ok(o.stdout.trim().to_string())
}

// --- named operations -------------------------------------------------------
//
// Every git argv this project runs lives in this file. Elsewhere a caller asks
// for an operation by name — `config(dir, key)`, not `["config", key]` — so the
// set of things 5W asks of a version-control system is a list one can read,
// and a second system can be put behind it (#21). Each returns exactly what
// its argv returned, so a call site changes in spelling only.
//
// `git`, `opt`, `ok`, `raw`, `raw_bytes` and `pinned_diff` are private for that
// reason: a module that wants a quick `rev-parse` cannot reach past this list,
// it has to add to it, and the compiler says so rather than a convention.

/// The common git directory, absolute: one directory shared by every worktree.
/// Found once for the run (`discover`), whichever directory asks.
pub fn common_dir(_dir: &Path) -> Res<String> {
    Ok(ctx()?.common.to_string_lossy().into_owned())
}

/// Where this repository's hooks live, absolute — `core.hooksPath` included.
pub fn hooks_dir(dir: &Path) -> Option<String> {
    opt(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
    )
}

/// `core.hooksPath` as configured, `~` expanded and nothing resolved: unlike
/// `hooks_dir`, which follows a symlink on the way and so hides it. None: unset.
pub fn hooks_path_config(dir: &Path) -> Option<String> {
    opt(dir, &["config", "--type=path", "--get", "core.hooksPath"]).filter(|s| !s.is_empty())
}

/// The root of the worktree `dir` stands in; `None` outside one.
pub fn toplevel(dir: &Path) -> Option<String> {
    opt(dir, &["rev-parse", "--show-toplevel"])
}

/// Every local branch, by short name, one per line.
pub fn branches(dir: &Path) -> Res<String> {
    git(
        dir,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    )
}

/// Whether git would take `name` as a branch name.
pub fn is_branch_name(dir: &Path, name: &str) -> bool {
    ok(dir, &["check-ref-format", "--branch", name])
}

/// Commits in `range`, counted.
pub fn count(dir: &Path, range: &str) -> Res<String> {
    git(dir, &["rev-list", "--count", "--end-of-options", range])
}

/// Commits in `range`, counted; `None` when either end is unknown.
pub fn count_opt(dir: &Path, range: &str) -> Option<String> {
    opt(dir, &["rev-list", "--count", "--end-of-options", range])
}

/// `git diff --shortstat` over `range`, as one line.
pub fn shortstat(dir: &Path, range: &str) -> Option<String> {
    opt(dir, &["diff", "--shortstat", "--end-of-options", range])
}

/// The blob staged at `path` in `dir`'s index.
pub fn staged(dir: &Path, path: &str) -> Option<String> {
    opt(dir, &["show", "--end-of-options", &format!(":{path}")])
}

/// The committer time of `sha`, seconds since the epoch.
pub fn commit_time(dir: &Path, sha: &str) -> Res<String> {
    git(dir, &["log", "-1", "--format=%ct", "--end-of-options", sha])
}

/// The first-parent line of `range`, newest first.
pub fn first_parents(dir: &Path, range: &str) -> Res<String> {
    git(
        dir,
        &["rev-list", "--first-parent", "--end-of-options", range],
    )
}

/// A config value; `None` when the key is unset.
pub fn config(dir: &Path, key: &str) -> Option<String> {
    opt(dir, &["config", "--end-of-options", key])
}

/// Every value of a multi-valued config key, one per line.
pub fn config_all(dir: &Path, key: &str) -> Option<String> {
    opt(dir, &["config", "--get-all", "--end-of-options", key])
}

/// Every key matching `pattern`, as `<key> <value>` lines.
pub fn config_matching(dir: &Path, pattern: &str) -> Option<String> {
    opt(
        dir,
        &["config", "--get-regexp", "--end-of-options", pattern],
    )
}

/// The same, of this repository's own config alone.
pub fn config_matching_local(dir: &Path, pattern: &str) -> Option<String> {
    opt(
        dir,
        &[
            "config",
            "--local",
            "--get-regexp",
            "--end-of-options",
            pattern,
        ],
    )
}

/// Set a config key in this repository.
pub fn config_set(dir: &Path, key: &str, value: &str) -> Res<()> {
    git(dir, &["config", "--end-of-options", key, value]).map(|_| ())
}

/// Add another value to a multi-valued config key, keeping the ones there.
pub fn config_add(dir: &Path, key: &str, value: &str) -> Res<()> {
    git(dir, &["config", "--add", "--end-of-options", key, value]).map(|_| ())
}

/// Drop a whole config section, if it is there.
pub fn config_remove_section(dir: &Path, section: &str) {
    let _ = raw(
        dir,
        &["config", "--remove-section", "--end-of-options", section],
        &[],
        None,
    );
}

/// What `origin/HEAD` points at, as a full ref name.
pub fn origin_head(dir: &Path) -> Option<String> {
    opt(dir, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"])
}

/// Stage `paths`, and nothing else.
pub fn stage(dir: &Path, paths: &[String]) -> Res<()> {
    let mut args = vec!["add", "--"];
    args.extend(paths.iter().map(String::as_str));
    git(dir, &args).map(|_| ())
}

/// Commit `paths` with `message`. On an unborn branch a pathspec commit is
/// refused, so there everything staged is committed instead.
pub fn commit_paths(dir: &Path, message: &str, paths: &[String]) -> Res<()> {
    let mut args = vec!["commit", "-q", "-m", message, "--"];
    args.extend(paths.iter().map(String::as_str));
    if rev(dir, "HEAD").is_none() {
        args.truncate(4);
    }
    git(dir, &args).map(|_| ())
}

/// The first-parent history of `paths` on `rev`, oldest first, as `audit`
/// replays it. `patch`: each commit's own diff at zero context, under
/// `%x01%x025w <sha> <time> <subject>`; otherwise every path each commit
/// touched, under `%x01<sha>`, the queue's own included.
pub fn queue_log(dir: &Path, rev: &str, paths: &[&str], patch: bool) -> Res<String> {
    let mut args = vec![
        "log",
        "--first-parent",
        "--diff-merges=first-parent",
        "--reverse",
        "--no-renames",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        // A queue with a NUL in it is still text; a binary diff has no lines.
        "--text",
    ];
    args.extend(match patch {
        true => ["-p", "-U0", "--format=%x01%x025w %H %ct %s"].as_slice(),
        false => ["--full-diff", "--name-only", "--format=%x01%H"].as_slice(),
    });
    args.extend(["--end-of-options", rev, "--"]);
    args.extend(paths);
    git(dir, &args)
}

/// The file `rev` holds at `path`; `None` when it holds none.
pub fn show_file(dir: &Path, rev: &str, path: &str) -> Option<String> {
    opt(dir, &["show", "--end-of-options", &format!("{rev}:{path}")])
}

/// `git show <spec>` as it ran, for a caller that reads the failure or needs
/// its own environment. `spec` is a revision, or `<rev>:<path>`, or `:<path>`.
pub fn show_raw(dir: &Path, spec: &str, env: &[(&str, &str)]) -> Res<Out> {
    raw(dir, &["show", "--end-of-options", spec], env, None)
}

/// Whether `rev` holds anything at `path`.
pub fn has_file(dir: &Path, rev: &str, path: &str) -> bool {
    ok(
        dir,
        &[
            "cat-file",
            "-e",
            "--end-of-options",
            &format!("{rev}:{path}"),
        ],
    )
}

/// The names staged for commit, as `git diff --cached --name-only` prints them.
pub fn staged_names(dir: &Path, env: &[(&str, &str)]) -> Res<Out> {
    raw(dir, &["diff", "--cached", "--name-only"], env, None)
}

/// The index entries matching `pathspec`, `<mode> <sha> <stage>\t<name>` each.
pub fn index_entries(dir: &Path, pathspec: &str) -> Option<String> {
    opt(dir, &["ls-files", "-s", "--", pathspec])
}

/// The tree entry `rev` holds for exactly `name`.
pub fn tree_entry(dir: &Path, rev: &str, name: &str) -> Option<String> {
    opt(
        dir,
        &[
            "ls-tree",
            "--full-tree",
            "--end-of-options",
            rev,
            "--",
            name,
        ],
    )
}

/// A path inside the git directory (`MERGE_HEAD`, `hooks`), whether or not it exists.
pub fn git_path(dir: &Path, name: &str) -> Option<String> {
    opt(dir, &["rev-parse", "--git-path", name])
}

/// The commits of `range`, oldest first.
pub fn rev_list_reverse(dir: &Path, range: &str) -> Res<String> {
    git(dir, &["rev-list", "--reverse", "--end-of-options", range])
}

/// Whether `a` is an ancestor of `b` — `b` itself counts.
pub fn is_ancestor(dir: &Path, a: &str, b: &str) -> bool {
    ok(
        dir,
        &["merge-base", "--is-ancestor", "--end-of-options", a, b],
    )
}

/// The best common ancestor of `a` and `b`.
pub fn merge_base(dir: &Path, a: &str, b: &str) -> Res<String> {
    git(dir, &["merge-base", "--end-of-options", a, b])
}

/// The best common ancestor of `a` and `b`; `None` when they share none.
pub fn merge_base_opt(dir: &Path, a: &str, b: &str) -> Option<String> {
    opt(dir, &["merge-base", "--end-of-options", a, b])
}

/// Every best common ancestor of `a` and `b`, one per line.
pub fn merge_bases(dir: &Path, a: &str, b: &str) -> Option<String> {
    opt(dir, &["merge-base", "--all", "--end-of-options", a, b])
}

/// `<commit> <parent>...` for one commit.
pub fn commit_parents(dir: &Path, commit: &str) -> Res<String> {
    git(
        dir,
        &[
            "rev-list",
            "--parents",
            "-n",
            "1",
            "--end-of-options",
            commit,
        ],
    )
}

/// Every path a commit changed against its first parent, a root commit included.
pub fn changed_names(dir: &Path, commit: &str) -> Res<String> {
    git(
        dir,
        &[
            "diff-tree",
            "--no-commit-id",
            "--name-only",
            "-r",
            "--root",
            "--end-of-options",
            commit,
        ],
    )
}

/// One commit's subject line.
pub fn subject(dir: &Path, commit: &str) -> Res<String> {
    git(
        dir,
        &["log", "-1", "--format=%s", "--end-of-options", commit],
    )
}

/// The newest commit on `rev`'s first-parent line that touched `path`.
pub fn last_touch(dir: &Path, rev: &str, path: &str) -> Option<String> {
    opt(
        dir,
        &[
            "log",
            "--first-parent",
            "--format=%H",
            "--end-of-options",
            rev,
            "--",
            path,
        ],
    )
}

/// Git's own judgement of `name` as a branch name, with its reason.
pub fn check_branch_name(dir: &Path, name: &str) -> Res<String> {
    git(dir, &["check-ref-format", "--branch", name])
}

/// Create `branch` at `from`.
pub fn create_branch(dir: &Path, branch: &str, from: &str) -> Res<()> {
    git(dir, &["branch", "--end-of-options", branch, from]).map(|_| ())
}

/// Run `git worktree <args> --end-of-options <path> <then>`, the path as its own bytes:
/// read lossily, it could name another worktree.
fn worktree_cmd(dir: &Path, args: &[&str], path: &Path, then: &[&str]) -> Res<()> {
    let mut all: Vec<&std::ffi::OsStr> = args.iter().map(|a| a.as_ref()).collect();
    all.extend(["--end-of-options".as_ref(), path.as_os_str()]);
    all.extend(then.iter().map(|a| -> &std::ffi::OsStr { a.as_ref() }));
    let r = locate(dir).and_then(|at| raw_at(&at, &all, &[], None));
    forget_trees();
    let (ok, _, err) = r?;
    if !ok {
        return Err(format!(
            "git {} {}: {}",
            args.join(" "),
            esc_path(path),
            err.trim()
        ));
    }
    Ok(())
}

/// Check `branch` out in a worktree at `path`.
pub fn worktree_add(dir: &Path, path: &Path, branch: &str) -> Res<()> {
    worktree_cmd(dir, &["worktree", "add"], path, &[branch])
}

/// Check `commit` out in a worktree at `path`, on no branch.
pub fn worktree_add_detached(dir: &Path, path: &Path, commit: &str) -> Res<()> {
    let args = [
        // Every file, whatever the repository's own checkouts leave out.
        "-c",
        "core.sparseCheckout=false",
        "worktree",
        "add",
        "--quiet",
        // Over the record of one whose directory is gone.
        "--force",
        "--detach",
    ];
    worktree_cmd(dir, &args, path, &[commit])
}

/// Whether every file of `dir`'s index is checked out and compared by status:
/// none marked skip-worktree or assume-unchanged.
pub fn whole_checkout(dir: &Path) -> Res<bool> {
    Ok(git(dir, &["ls-files", "-v", "-z"])?
        .split('\0')
        .all(|l| !l.starts_with(|c: char| c == 'S' || c.is_ascii_lowercase())))
}

/// Remove the worktree at `path`, changes and all: the caller checks first
/// what may not be lost. Always `--force`, because without it git checks the
/// worktree is clean by running `git status` through the worktree's own `.git`
/// — a file whoever writes the checkout can point at a repository of theirs.
/// A locked worktree is still refused: that takes `--force` twice.
pub fn worktree_remove(dir: &Path, path: &Path) -> Res<()> {
    worktree_cmd(dir, &["worktree", "remove", "--force"], path, &[])
        .map_err(|e| busy(&esc_path(path), e))
}

/// A worktree another process has mounted (a running agent's sandbox) cannot be
/// deleted until it lets go: say that, in one line, instead of git's raw error.
fn busy(path: &str, e: String) -> String {
    if e.contains("Device or resource busy") {
        format!(
            "{path} is in use (Device or resource busy), probably by a running agent's sandbox; retry once it ends"
        )
    } else {
        e
    }
}

/// A submodule checked out in a worktree, with the git directory git keeps for
/// it under that worktree's own: `modules/<name>`. Never the one its `.git`
/// names — a file anyone who writes the checkout can point anywhere.
pub struct Sub {
    /// Its path from the worktree's top, through the submodules it sits in,
    /// escaped (`esc`) for printing: the bytes git gave are in `work_tree`.
    pub path: String,
    /// The worktree's top, which removing it starts from.
    root: PathBuf,
    work_tree: PathBuf,
    /// `None` when git keeps none there: its `.git` is a directory of its own
    /// inside the worktree, which nothing here reads.
    git_dir: Option<PathBuf>,
    /// Where git would keep it, whether or not anything is there.
    kept: Option<PathBuf>,
    /// Its name in `.gitmodules`, else its path.
    name: Vec<u8>,
    /// The repository it is a submodule of.
    parent: Loc,
    /// Not checked out — no `.git` — yet a directory with files in it: git's
    /// status does not look there, and removing the worktree deletes them.
    stray: bool,
    /// The submodules checked out inside it, read once (`nested`).
    inside: std::cell::OnceCell<Result<Vec<Sub>, String>>,
}

impl Sub {
    pub fn has_git_dir(&self) -> bool {
        self.git_dir.is_some()
    }

    /// A directory with files in it where a submodule is not checked out.
    pub fn is_stray(&self) -> bool {
        self.stray
    }

    fn at(&self) -> Res<Loc> {
        let g = self.git_dir.clone().ok_or_else(|| {
            format!(
                "submodule {} keeps its git directory in the worktree",
                self.path
            )
        })?;
        Ok(Loc {
            cwd: self.work_tree.clone(),
            git_dir: g,
            work_tree: Some(self.work_tree.clone()),
        })
    }
}

/// The submodules checked out in the worktree at `dir`.
pub fn submodules(dir: &Path) -> Res<Vec<Sub>> {
    let at = locate(dir)?;
    let top = at
        .work_tree
        .ok_or_else(|| format!("{} has no work tree", dir.display()))?;
    subs_in(&top, &top, &at.git_dir, "")
}

/// The submodules checked out inside `sub`.
pub fn nested(sub: &Sub) -> Res<&[Sub]> {
    sub.inside
        .get_or_init(|| match &sub.git_dir {
            Some(g) => subs_in(&sub.root, &sub.work_tree, g, &format!("{}/", sub.path)),
            None => Ok(Vec::new()),
        })
        .as_deref()
        .map_err(Clone::clone)
}

fn subs_in(root: &Path, top: &Path, git_dir: &Path, prefix: &str) -> Res<Vec<Sub>> {
    use std::os::unix::ffi::OsStrExt;
    let at = Loc {
        cwd: top.to_path_buf(),
        git_dir: git_dir.to_path_buf(),
        work_tree: Some(top.to_path_buf()),
    };
    let (ok, out, err) = raw_at(&at, &["ls-files", "--stage", "-z"], &[], None)?;
    if !ok {
        return Err(format!("git ls-files: {}", esc_text(err.trim())));
    }
    // A conflicted gitlink has an entry for each of up to three stages.
    let mut seen = std::collections::BTreeSet::new();
    let links: Vec<&[u8]> = gitlinks(&out).filter(|p| seen.insert(*p)).collect();
    if links.is_empty() {
        return Ok(Vec::new());
    }
    let names = module_names(&at, top);
    let mut v = Vec::new();
    for path in links {
        malformed(top, "a submodule path in the index", path)?;
        let work_tree = top.join(std::ffi::OsStr::from_bytes(path));
        let kept = kept_git_dir(git_dir, &names, path);
        let name = names
            .iter()
            .find(|(_, p)| p == path)
            .map_or(path, |(n, _)| n.as_slice());
        let mut sub = Sub {
            path: format!("{prefix}{}", esc_bytes(path)),
            root: root.to_path_buf(),
            work_tree,
            git_dir: None,
            kept: kept.clone(),
            name: name.to_vec(),
            parent: at.clone(),
            stray: false,
            inside: std::cell::OnceCell::new(),
        };
        match sub.work_tree.join(".git").symlink_metadata() {
            Err(_) => {
                // Not checked out: an empty directory is how git leaves one.
                let real = sub.work_tree.symlink_metadata().is_ok_and(|m| m.is_dir());
                sub.stray =
                    real && std::fs::read_dir(&sub.work_tree).is_ok_and(|mut d| d.next().is_some());
                if !sub.stray {
                    continue;
                }
            }
            // A `.git` directory holds the submodule's own history and state;
            // the kept one, if any, is not what is checked out there.
            Ok(m) => sub.git_dir = kept.filter(|k| !m.is_dir() && k.is_dir()),
        }
        v.push(sub);
    }
    Ok(v)
}

/// Whether a path an index, tree or `.gitmodules` gives for a submodule is one
/// git itself would not take (`verify_path`): empty, absolute, or with an empty,
/// `.`, `..` or `.git` component.
fn is_malformed(path: &[u8]) -> bool {
    path.is_empty()
        || path
            .split(|b| *b == b'/')
            .any(|c| c.is_empty() || c == b"." || c == b".." || c.eq_ignore_ascii_case(b".git"))
}

/// Refuse a gitlink path in the index or a tree that is malformed
/// (`is_malformed`). Whoever writes a worktree writes its index, and a path like
/// `../x` would have a removal act on a neighbour's files, so the operation stops
/// rather than skip the entry. (`.gitmodules` entries like it are skipped, as git
/// does: they name nothing, and a gitlink's own path is what is checked.)
fn malformed(top: &Path, what: &str, path: &[u8]) -> Res<()> {
    if is_malformed(path) {
        return Err(format!(
            "{what} in {}, {}, is not a plain relative path (it is absolute or has an empty, '.', '..' or '.git' component): the index is corrupt or hostile, so 5w acts on nothing there; if only this worktree's index has it, remove the worktree directory by hand and run git worktree prune; if it is committed, fix the branch: remove that entry there",
            esc_path(top),
            esc_bytes(path)
        ));
    }
    Ok(())
}

/// The paths of the gitlinks in `ls-files --stage -z` or `ls-tree -r -z` output,
/// as the bytes git gives them.
fn gitlinks(out: &[u8]) -> impl Iterator<Item = &[u8]> {
    out.split(|b| *b == 0).filter_map(|e| {
        let tab = e.iter().position(|b| *b == b'\t')?;
        let (meta, path) = (&e[..tab], &e[tab + 1..]);
        meta.starts_with(b"160000 ").then_some(path)
    })
}

/// The `ignore` setting of the submodule `name`: the repository's config, which
/// overrides `.gitmodules`.
fn module_ignore(at: &Loc, name: &[u8]) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let top = at.work_tree.as_deref()?;
    let key = [b"submodule.", name, b".ignore"].concat();
    let key = OsStr::from_bytes(&key);
    let gitmodules = top.join(".gitmodules");
    let get = |args: &[&OsStr]| {
        raw_at(at, args, &[], None)
            .ok()
            .filter(|(ok, _, _)| *ok)
            .map(|(_, o, _)| String::from_utf8_lossy(&o).trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let word = OsStr::new;
    get(&[word("config"), word("--get"), key]).or_else(|| {
        is_regular(&gitmodules)
            .then(|| {
                get(&[
                    word("config"),
                    word("-f"),
                    gitmodules.as_os_str(),
                    word("--get"),
                    key,
                ])
            })
            .flatten()
    })
}

/// Whether `p` is a regular file, not followed: a FIFO or a link to a terminal
/// would hang the `git config -f` that reads it.
fn is_regular(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_file())
}

/// Each submodule's (name, path) as the work tree's `.gitmodules` gives them, as
/// bytes. An entry whose name or path git would not take (`is_malformed`) is
/// skipped, as git skips it: it names nothing, so a gitlink at that path is read
/// as one with no entry — `kept_git_dir` falls back to the gitlink's own path,
/// which `malformed` has checked — and the name never builds a path. A
/// `.gitmodules` that is not a regular file is read as absent.
fn module_names(at: &Loc, top: &Path) -> Vec<(Vec<u8>, Vec<u8>)> {
    let gitmodules = top.join(".gitmodules");
    if !is_regular(&gitmodules) {
        return Vec::new();
    }
    let listed = raw_at(
        at,
        &[
            std::ffi::OsStr::new("config"),
            "-f".as_ref(),
            gitmodules.as_os_str(),
            "-z".as_ref(),
            "--get-regexp".as_ref(),
            r"^submodule\..*\.path$".as_ref(),
        ],
        &[],
        None,
    )
    .map(|(_, o, _)| o)
    .unwrap_or_default();
    let mut v = Vec::new();
    for e in listed.split(|b| *b == 0) {
        let Some(nl) = e.iter().position(|b| *b == b'\n') else {
            continue;
        };
        let (key, path) = (&e[..nl], &e[nl + 1..]);
        let Some(name) = key
            .strip_prefix(b"submodule.")
            .and_then(|k| k.strip_suffix(b".path"))
        else {
            continue;
        };
        if !is_malformed(name) && !is_malformed(path) {
            v.push((name.to_vec(), path.to_vec()));
        }
    }
    v
}

/// The git directory git keeps for the submodule at `path` under `git_dir`:
/// `modules/<name>`, the name what `.gitmodules` gives for the path, else the
/// path. Names come from `module_names`, which skips a bad one, and paths are
/// checked (`malformed`) before they get here.
fn kept_git_dir(git_dir: &Path, names: &[(Vec<u8>, Vec<u8>)], path: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let name = names
        .iter()
        .find(|(_, p)| p == path)
        .map_or(path, |(n, _)| n.as_slice());
    Some(
        git_dir
            .join("modules")
            .join(std::ffi::OsStr::from_bytes(name)),
    )
}

/// Refuse a rebase or merge in the worktree `at` while a submodule there, at a gitlink
/// the index or `revs` record, has a `.git` other than a gitfile naming the git
/// directory git keeps for it. A merge meeting the submodule looks inside it
/// through that `.git`, which whoever writes the checkout can point at a
/// repository of theirs (whose config git then reads); one that names the kept
/// directory leads where only git writes, while the caller cannot write the
/// worktree's own git directory (README, the allowlist).
fn subs_kept(at: &Loc, revs: &[&str]) -> Res<()> {
    use std::os::unix::ffi::OsStrExt;
    let Some(top) = &at.work_tree else {
        return Ok(());
    };
    let list = |args: &[&str]| -> Res<Vec<u8>> {
        let (ok, out, err) = raw_at(at, args, &[], None)?;
        if !ok {
            return Err(format!("git {}: {}", args.join(" "), esc_text(err.trim())));
        }
        Ok(out)
    };
    let mut lists = vec![list(&["ls-files", "--stage", "-z"])?];
    for rev in revs {
        lists.push(list(&[
            "ls-tree",
            "-r",
            "-z",
            "--end-of-options",
            rev,
            "--",
        ])?);
    }
    let names = module_names(at, top);
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let mut seen = std::collections::BTreeSet::new();
    for path in lists.iter().flat_map(|l| gitlinks(l)) {
        if !seen.insert(path) {
            continue;
        }
        malformed(top, "a submodule path", path)?;
        let w = top.join(std::ffi::OsStr::from_bytes(path));
        let dotgit = w.join(".git");
        let Ok(m) = dotgit.symlink_metadata() else {
            continue; // not checked out: git uses the kept one
        };
        let kept = kept_git_dir(&at.git_dir, &names, path);
        // Git reads no gitfile past 1 MB; nor is one read here, which keeps
        // a sparse multi-GB `.git` out of memory.
        if m.is_file() && m.len() > GITFILE_MAX {
            let shown = esc_bytes(path);
            if let Some(m) = unplain(&shown, top, &w) {
                return Err(m);
            }
            return Err(format!(
                "submodule {shown}: its .git is over 1 MB, not a gitfile git reads; {}, then retry",
                by_hand(&w, false)
            ));
        }
        let named = m
            .is_file()
            .then(|| gitfile(&dotgit).ok().flatten())
            .flatten()
            .map(|p| w.join(p));
        let sound = match (&named, &kept) {
            (Some(n), Some(k)) => real(n).is_some_and(|n| Some(n) == real(k)),
            _ => false,
        };
        if !sound {
            let shown = esc_bytes(path);
            if let Some(m) = unplain(&shown, top, &w) {
                return Err(m);
            }
            return Err(format!(
                "submodule {shown}: its .git is not a gitfile naming {}; {}, then retry",
                kept.map_or("modules/<name>".into(), |k| esc_path(&k)),
                by_hand(&w, false)
            ));
        }
    }
    Ok(())
}

/// Whether a submodule has uncommitted or untracked files of its own, other
/// than an untracked placeholder, device, FIFO or socket (`dirty`).
pub fn sub_dirty(sub: &Sub) -> Res<bool> {
    sub_status(sub, true)
}

fn sub_status(sub: &Sub, untracked: bool) -> Res<bool> {
    let flag = if untracked {
        "--untracked-files=all"
    } else {
        "--untracked-files=no"
    };
    let (ok, out, err) = raw_at(
        &sub.at()?,
        &[
            "status",
            "--porcelain",
            "-z",
            flag,
            "--ignore-submodules=dirty",
        ],
        &[],
        None,
    )?;
    if !ok {
        return Err(format!(
            "git status in {}: {}",
            sub.path,
            esc_text(err.trim())
        ));
    }
    Ok(recordable_change(&out, &sub.work_tree))
}

/// `dirty`, and uncommitted or untracked files inside the submodules `subs`
/// (`submodules`) checked out in the worktree at `dir`, nested ones included —
/// each read through the git directory git keeps for it (`sub_dirty`). One whose
/// `.git` is not a gitfile naming that directory is not read at all: refused,
/// naming the fix. A submodule the repository asks to ignore is looked at as
/// git's own status would: `all` or `dirty` not at all, `untracked` without its
/// untracked files.
pub fn dirty_deep(dir: &Path, subs: &[Sub]) -> Res<bool> {
    fn any(dir: &Path, subs: &[Sub]) -> Res<bool> {
        for sub in subs {
            if sub.stray {
                continue; // `wt rm` and `ship` refuse these: nothing is committed from them
            }
            if !sub.has_git_dir() {
                return Err(absorb_fix(sub));
            }
            let ignore = module_ignore(&sub.parent, &sub.name)
                .or_else(|| diff_ignore_submodules(dir).clone());
            let own = match ignore.as_deref() {
                Some("all" | "dirty") => continue,
                Some("untracked") => sub_status(sub, false)?,
                _ => sub_dirty(sub)?,
            };
            if own || any(dir, nested(sub)?)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    Ok(dirty(dir)? || any(dir, subs)?)
}

/// The submodule that makes `dirty_deep` true of `dir`, when `dir` itself has
/// nothing uncommitted: a commit there passes over it, so a refusal names it.
pub fn dirty_only_in<'a>(dir: &Path, subs: &'a [Sub]) -> Res<Option<&'a Sub>> {
    if dirty(dir)? {
        return Ok(None);
    }
    Ok(subs
        .iter()
        .find(|s| dirty_deep(dir, std::slice::from_ref(*s)).unwrap_or(true)))
}

/// The refusal for a submodule 5w cannot read through the git directory git
/// keeps for it, naming the state and, in words, what to do by hand — no command
/// is printed, for a path whoever wrote the checkout chose is not one to build
/// shell text from, and the owner's own git run inside such a `.git` would obey
/// the config in it.
pub fn absorb_fix(sub: &Sub) -> String {
    let path = &sub.path;
    if let Some(m) = unplain(path, &sub.root, &sub.work_tree) {
        return m;
    }
    let root = esc_path(&sub.root);
    match sub.work_tree.join(".git").symlink_metadata() {
        Ok(m) if m.is_dir() => format!(
            "submodule {path} has its history in a .git directory inside {root}, which 5w does not read; {}, then retry",
            by_hand(&sub.work_tree, false)
        ),
        Ok(m) if m.file_type().is_symlink() => format!(
            "submodule {path}: its .git is a symlink, which 5w does not follow; {}, then retry",
            by_hand(&sub.work_tree, false)
        ),
        _ => format!(
            "submodule {path}: its .git is a gitfile but git keeps no directory at {}, so there is nothing to read; {}, then retry",
            sub.kept
                .as_ref()
                .map_or("<gitdir>/modules/<name>".into(), |k| esc_path(k)),
            by_hand(&sub.work_tree, true)
        ),
    }
}

/// `b` made harmless to print, as the bytes it is: anything but a letter, a digit
/// or one of `._+,@=:/-` becomes `\xNN` (`\u{..}` past a byte). That takes in
/// control characters, newline and ESC, every shell-special character (space,
/// quotes, backtick, backslash, `;|&$()<>*?[]#~`), and the Unicode format
/// characters (bidirectional controls U+202A-U+202E and U+2066-U+2069, the
/// zero-width U+200B-U+200F, U+FEFF), none of which is alphanumeric; an invalid
/// UTF-8 byte is `\xNN` too. A shell that is pasted the result reads `\x41` as
/// the letters `x41`, so it names a file and runs nothing.
pub fn esc_bytes(mut b: &[u8]) -> String {
    fn put(o: &mut String, c: char) {
        if (c.is_alphanumeric() && !('\u{200b}'..='\u{200f}').contains(&c))
            || "._+,@=:/-".contains(c)
        {
            o.push(c);
        } else if (c as u32) < 0x100 {
            o.push_str(&format!("\\x{:02x}", c as u32));
        } else {
            o.push_str(&format!("\\u{{{:x}}}", c as u32));
        }
    }
    let mut o = String::with_capacity(b.len());
    loop {
        match std::str::from_utf8(b) {
            Ok(s) => {
                s.chars().for_each(|c| put(&mut o, c));
                return o;
            }
            Err(e) => {
                let (good, rest) = b.split_at(e.valid_up_to());
                std::str::from_utf8(good)
                    .unwrap()
                    .chars()
                    .for_each(|c| put(&mut o, c));
                let bad = e.error_len().unwrap_or(rest.len());
                for x in &rest[..bad] {
                    o.push_str(&format!("\\x{x:02x}"));
                }
                b = &rest[bad..];
            }
        }
    }
}

/// Error text from git or the OS made harmless to print: the characters `out::unseen`
/// lists escaped (newline as `\n`, ESC as `\x1b`), the rest left readable. A path in it
/// that git quoted is its own; none is built into a command.
pub fn esc_text(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            c if crate::out::unseen(c) => o.push_str(&crate::out::escaped(c)),
            c => o.push(c),
        }
    }
    o
}

/// `esc_bytes` of a path.
pub fn esc_path(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    esc_bytes(p.as_os_str().as_bytes())
}

/// The first component of `path`, below `root`, that is not a real directory:
/// a symlink, or missing. Every one on the way is looked at without following.
fn not_real_dir(root: &Path, path: &Path) -> Option<PathBuf> {
    let rel = path.strip_prefix(root).ok()?;
    let mut p = root.to_path_buf();
    for c in rel.components() {
        p.push(c);
        if !matches!(c, std::path::Component::Normal(_))
            || !p.symlink_metadata().is_ok_and(|m| m.is_dir())
        {
            return Some(p);
        }
    }
    None
}

/// The refusal for a submodule whose path runs through a symlink (or outside
/// `root`): what is behind it is not the worktree's, so nothing is read or
/// advised through it. `path` is shown as given (`esc`).
fn unplain(path: &str, root: &Path, w: &Path) -> Option<String> {
    let bad = if w.strip_prefix(root).is_ok() {
        not_real_dir(root, w)?
    } else {
        w.to_path_buf()
    };
    Some(format!(
        "submodule {path}: {} is a symlink or not a directory inside the worktree, so 5w does not act through it and says nothing of what is behind it; remove that link by hand, then retry",
        esc_path(&bad)
    ))
}

/// What to do by hand about the submodule's directory `w`, a real directory
/// inside the worktree (`unplain`), in words: it is for the owner to act, after
/// checking with `ls -ld` that it is a real directory and not a link.
fn by_hand(w: &Path, discard: bool) -> String {
    let w = esc_path(w);
    if discard {
        format!(
            "by hand, check with ls -ld that the submodule's directory {w} is a real directory, not a link, then remove it (this discards its working files) and leave an empty directory in its place"
        )
    } else {
        format!(
            "by hand, check with ls -ld that the submodule's directory {w} is a real directory, not a link, then move it out of the worktree whole, history and files, and leave an empty directory in its place"
        )
    }
}

/// Commits a submodule has that only it has: reachable from HEAD or a local
/// branch, but from no remote-tracking ref. A gitlink recording one does not
/// make it safe: the superproject's branch outlives the worktree.
pub fn sub_only_here(sub: &Sub) -> Res<bool> {
    let (ok, out, err) = raw_at(
        &sub.at()?,
        &["rev-list", "--branches", "HEAD", "--not", "--remotes", "--"],
        &[],
        None,
    )?;
    if !ok {
        return Err(format!(
            "git rev-list in {}: {}",
            sub.path,
            esc_text(err.trim())
        ));
    }
    Ok(!out.is_empty())
}

/// Take a submodule out of its worktree as git sees it: its `.git` removed — a
/// gitfile, or a git directory kept there — so git counts it not checked out
/// and removes its files with the worktree. Not through a symlink: a path that
/// leads through one could reach outside the worktree.
pub fn unpopulate(sub: &Sub) -> Res<()> {
    let dotgit = sub.work_tree.join(".git");
    if dotgit.strip_prefix(&sub.root).is_err() {
        return Err(format!("submodule {} is outside its worktree", sub.path));
    }
    let bad = not_real_dir(&sub.root, &sub.work_tree).or_else(|| {
        dotgit
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
            .then(|| dotgit.clone())
    });
    if let Some(p) = bad {
        return Err(format!(
            "submodule {}: {} is a symlink; remove it by hand",
            sub.path,
            esc_path(&p)
        ));
    }
    let m = dotgit
        .symlink_metadata()
        .map_err(|e| format!("{}: {}", esc_path(&dotgit), esc_text(&e.to_string())))?;
    let r = if m.is_dir() {
        std::fs::remove_dir_all(&dotgit)
    } else {
        std::fs::remove_file(&dotgit)
    };
    r.map_err(|e| format!("{}: {}", esc_path(&dotgit), esc_text(&e.to_string())))
}

/// The git directory of the worktree at `dir`, absolute.
pub fn worktree_git_dir(dir: &Path) -> Res<PathBuf> {
    Ok(locate(dir)?.git_dir)
}

/// Delete `branch`, but only while it still points at `tip`.
pub fn delete_branch_at(dir: &Path, branch: &str, tip: &str) -> Res<()> {
    git(
        dir,
        &[
            "update-ref",
            "-d",
            "--end-of-options",
            &format!("refs/heads/{branch}"),
            tip,
        ],
    )
    .map(|_| ())
}

/// Every local branch as `<sha> <full ref>`.
pub fn branch_tips(dir: &Path) -> Option<String> {
    opt(
        dir,
        &[
            "for-each-ref",
            "--format=%(objectname) %(refname)",
            "refs/heads",
        ],
    )
}

/// Every local branch, by full ref name.
pub fn branch_refs(dir: &Path) -> Res<String> {
    git(dir, &["for-each-ref", "--format=%(refname)", "refs/heads"])
}

/// `<commit> <parent>...` for every commit on a branch but not on `rev`.
pub fn tips_outside(dir: &Path, rev: &str) -> Option<String> {
    opt(
        dir,
        &[
            "rev-list",
            "--parents",
            "--branches",
            "--end-of-options",
            &format!("^{rev}"),
        ],
    )
}

/// Each path changed between `from` and `to` (the worktree when `to` is None),
/// as `--raw -z` records it: mode, blob and status per path, names unabbreviated.
pub fn raw_diff(dir: &Path, from: &str, to: Option<&str>) -> Res<String> {
    let mut args = vec![
        "diff",
        "--raw",
        "-z",
        "--no-renames",
        "--full-index",
        "--no-abbrev",
        no_sub_status(dir),
        "--end-of-options",
        from,
    ];
    args.extend(to);
    git(dir, &args)
}

/// The names of changed files, NUL-separated: staged against HEAD, or working
/// against the index.
pub fn changed_names_z(dir: &Path, cached: bool) -> Res<String> {
    let mut args = vec!["diff"];
    if cached {
        args.push("--cached");
    }
    args.extend(["--name-only", "-z", "--no-renames", no_sub_status(dir)]);
    git(dir, &args)
}

/// Whether git ignores `path` (relative to `dir`) or has it tracked: a link made
/// there is shared by `git add -A` unless an ignore rule covers it.
pub fn is_ignored(dir: &Path, path: &str) -> bool {
    ok(dir, &["check-ignore", "-q", "--", path])
}

/// Untracked files git does not ignore, NUL-separated.
pub fn untracked(dir: &Path) -> Res<String> {
    git(dir, &["ls-files", "-o", "--exclude-standard", "-z"])
}

/// Hash `text` as a blob without writing it.
pub fn hash_object_stdin(dir: &Path, text: &str) -> Res<Out> {
    raw(dir, &["hash-object", "--stdin"], &[], Some(text))
}

/// Hash the file at `path` as a blob without writing it.
pub fn hash_object(dir: &Path, path: &str) -> Res<Out> {
    raw(dir, &["hash-object", "--", path], &[], None)
}

/// Hash each file named on `list`, one path a line.
pub fn hash_object_paths(dir: &Path, list: &str) -> Res<Out> {
    raw(dir, &["hash-object", "--stdin-paths"], &[], Some(list))
}

/// Which of the objects named on `query` this repository has, one answer a line.
pub fn objects_present(dir: &Path, query: &str) -> Res<Out> {
    raw(
        dir,
        &["cat-file", "--batch-check=%(objectname)"],
        &[],
        Some(query),
    )
}

/// Take `paths` out of the index, leaving the working files alone.
pub fn unstage(dir: &Path, paths: &[&str], env: &[(&str, &str)]) -> Res<Out> {
    let mut args = vec!["rm", "--cached", "-q", "--ignore-unmatch", "--"];
    args.extend(paths);
    raw(dir, &args, env, None)
}

/// Put `paths` back to HEAD, in the index and the working tree both.
pub fn restore_from_head(dir: &Path, paths: &[&str], env: &[(&str, &str)]) -> Res<Out> {
    let mut args = vec![
        "restore",
        "--source=HEAD",
        "--staged",
        "--worktree",
        "--no-recurse-submodules",
        "--",
    ];
    args.extend(paths);
    raw(dir, &args, env, None)
}

/// Tracked changes in a worktree, `git status --porcelain` with untracked
/// files left out.
pub fn tracked_changes(dir: &Path) -> Res<String> {
    git(
        dir,
        &[
            "status",
            "--porcelain",
            "--untracked-files=no",
            no_sub_status(dir),
        ],
    )
}

/// A worktree's status with every untracked and ignored file listed.
pub fn status_with_ignored(dir: &Path) -> Res<String> {
    git(
        dir,
        &[
            "status",
            "--porcelain",
            "--ignored",
            "--untracked-files=all",
            no_sub_status(dir),
        ],
    )
}

/// How `repo`, nested in the worktree `dir`, is kept from being
/// lost with it, from where its `.git` leads: moved out it keeps its commits,
/// but not where a gitfile names a directory that goes with the worktree, under
/// its own git directory (a former submodule) or elsewhere in it.
pub fn embedded_way_out(dir: &Path, repo: &Nested) -> &'static str {
    use std::os::unix::ffi::OsStrExt;
    let tracked = match repo.kind {
        Kind::Left { readable: true } => {
            return "a submodule no longer checked out left it, with commits no remote has: push them with git's --git-dir naming it and --work-tree=., or delete it";
        }
        Kind::Left { readable: false } => {
            return "a submodule no longer checked out left it, and git cannot read it: move it elsewhere or delete it";
        }
        Kind::Bare => {
            return "a bare repository: move it out of the worktree, or list a cache's directory in worktrees.disposable";
        }
        Kind::Own { tracked } => tracked,
    };
    let top = dir.join(std::ffi::OsStr::from_bytes(&repo.path));
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let named = gitfile_leads(&top);
    let own = worktree_git_dir(dir).ok().and_then(|g| real(&g));
    match (named, own) {
        (Some(n), Some(own)) if n.starts_with(&own) && tracked => {
            "its commits are in this worktree's own git directory and go with it: push them, then delete its .git alone, as the worktree tracks files beside it"
        }
        (Some(n), Some(own)) if n.starts_with(&own) => {
            "its commits are in this worktree's own git directory and go with it: push them, then delete it"
        }
        (Some(n), _) if n.join("commondir").is_file() => {
            "a linked worktree: `git worktree move` or `git worktree remove` it"
        }
        // One inside the nested directory itself moves with it.
        (Some(n), _)
            if real(dir).is_some_and(|d| n.starts_with(d))
                && !real(&top).is_some_and(|t| n.starts_with(t)) =>
        {
            "its commits are in another directory of this worktree and go with it: push them, then delete it"
        }
        _ if tracked => {
            "its .git is beside files the worktree tracks: move that .git out of the worktree"
        }
        _ => "move it out of the worktree",
    }
}

/// A repository that removing a worktree deletes.
pub struct Nested {
    /// Its directory, as bytes: relative to the worktree with a trailing `/`, or
    /// absolute where it is `Kind::Left`.
    pub path: Vec<u8>,
    kind: Kind,
}

enum Kind {
    /// With a `.git` of its own; `tracked` when the worktree, or the submodule it is in,
    /// tracks files beside that.
    Own {
        tracked: bool,
    },
    Bare,
    /// The git directory of a submodule no longer checked out, under the worktree's own.
    Left {
        readable: bool,
    },
}

/// The repositories nested in the worktree `dir` other than its submodules, whose
/// history deleting the worktree would delete too: each directory with a `.git` of its
/// own that is not empty, and each bare one (`bare`) with nothing of it tracked here (one
/// that is tracked is a file of the project's, a test's say); then the ones submodules
/// left (`left_modules`). From a walk of the files, since git's status lists no `.git`
/// beside tracked files, nothing ignored in a submodule, and none git cannot read; git is
/// never run inside one in the checkout. Not looked into: what is found, symlinks, a
/// directory that cannot be listed (`writable::require` refuses it), and one `skip`
/// takes, given its path as `Nested` has it.
pub fn embedded_repos(dir: &Path, skip: impl Fn(&[u8]) -> bool) -> Res<Vec<Nested>> {
    use std::os::unix::ffi::OsStrExt;
    fn all<'a>(subs: &'a [Sub], v: &mut Vec<&'a Sub>) -> Res<()> {
        for s in subs {
            v.push(s);
            all(nested(s)?, v)?;
        }
        Ok(())
    }
    let own = submodules(dir)?;
    let mut subs = Vec::new();
    all(&own, &mut subs)?;
    let trees: std::collections::HashSet<&Path> =
        subs.iter().map(|s| s.work_tree.as_path()).collect();
    // Whether the index with the files here, the innermost submodule's, has any of `paths`.
    let tracked = |paths: &[PathBuf]| -> Res<bool> {
        let at = match subs
            .iter()
            .filter(|s| s.has_git_dir() && paths.iter().all(|p| p.starts_with(&s.work_tree)))
            .max_by_key(|s| s.work_tree.as_os_str().len())
        {
            Some(s) => s.at()?,
            None => locate(dir)?,
        };
        let root = at.work_tree.as_deref().unwrap_or(dir);
        let mut args: Vec<std::ffi::OsString> = ["ls-files", "-z", "--"].map(Into::into).to_vec();
        for p in paths {
            let mut spec = std::ffi::OsString::from(":(top,literal)");
            spec.push(p.strip_prefix(root).unwrap_or(p));
            args.push(spec);
        }
        // Set in the caller's environment, it would make the magic part of the name.
        let env = [("GIT_LITERAL_PATHSPECS", "0")];
        let (ok, out, err) = raw_at(&at, &args, &env, None)?;
        if !ok {
            return Err(format!("git ls-files: {}", esc_text(err.trim())));
        }
        Ok(!out.is_empty())
    };
    let mut found = Vec::new();
    // The directories the gitfiles found name: part of those repositories, not more.
    let mut named = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        if d != dir {
            let mut path = d
                .strip_prefix(dir)
                .unwrap_or(&d)
                .as_os_str()
                .as_bytes()
                .to_vec();
            path.push(b'/');
            if skip(&path) {
                continue;
            }
            if !trees.contains(d.as_path()) {
                let kind = if holds_something(&d.join(".git")) {
                    named.extend(gitfile_leads(&d));
                    Some(Kind::Own {
                        tracked: tracked(std::slice::from_ref(&d))?,
                    })
                } else if bare(&d) && !tracked(&BARE.map(|n| d.join(n)))? {
                    Some(Kind::Bare)
                } else {
                    None
                };
                if let Some(kind) = kind {
                    found.push(Nested { path, kind });
                    continue;
                }
            }
        }
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        todo.extend(
            rd.flatten()
                .filter(|e| e.file_name() != ".git" && e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| e.path()),
        );
    }
    // Only a bare one: a `.git` can name its own directory, or another's that names it.
    found.retain(|f| {
        let at = std::fs::canonicalize(dir.join(std::ffi::OsStr::from_bytes(&f.path)));
        !matches!(f.kind, Kind::Bare) || !at.is_ok_and(|at| named.contains(&at))
    });
    found.sort_by(|a, b| a.path.cmp(&b.path));
    named.extend(subs.iter().filter_map(|s| s.git_dir.clone()));
    found.extend(left_modules(dir, &named, skip)?);
    Ok(found)
}

/// What a git directory has at its top.
const BARE: [&str; 4] = ["HEAD", "packed-refs", "config", "objects"];

/// Whether `d` is a git directory, or was one before it lost a part: `objects` as git lays
/// it out, and a file beside it that git writes there. By `config` alone only with a
/// directory in `objects` that is git's own: other stores have the rest.
fn bare(d: &Path) -> bool {
    let has = |n: &str| is_regular(&d.join(n));
    let sure = has("HEAD") || has("packed-refs");
    let objects = d.join("objects");
    let laid_out = |n: &std::ffi::OsStr| {
        let n = n.as_encoded_bytes();
        let loose = n.len() == 2 && n.iter().all(u8::is_ascii_hexdigit);
        n == b"pack" || n == b"info" || (sure && loose)
    };
    (sure || has("config"))
        && objects.symlink_metadata().is_ok_and(|m| m.is_dir())
        && std::fs::read_dir(&objects)
            .is_ok_and(|rd| rd.flatten().any(|e| laid_out(&e.file_name())))
}

/// Whether `p` is there and is not an empty file or directory.
fn holds_something(p: &Path) -> bool {
    match p.symlink_metadata() {
        Err(_) => false,
        Ok(m) if m.is_dir() => std::fs::read_dir(p).map_or(true, |mut d| d.next().is_some()),
        Ok(m) => !m.is_file() || m.len() > 0,
    }
}

/// The git directories kept under the worktree `dir`'s own (`modules/<name>`) for
/// submodules no longer checked out there (`git rm` leaves one, and `deinit`), with
/// commits no remote has, a tag's alone aside, or that git cannot read. Not those `used`,
/// by a submodule or a repository found in the files, nor one whose name `skip` takes.
fn left_modules(dir: &Path, used: &[PathBuf], skip: impl Fn(&[u8]) -> bool) -> Res<Vec<Nested>> {
    use std::os::unix::ffi::OsStrExt;
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let used: Vec<PathBuf> = used.iter().map(|p| real(p)).collect();
    let mut left = Vec::new();
    // Each with the `modules` it is under, which its name starts from.
    let top = worktree_git_dir(dir)?.join("modules");
    let mut todo = vec![(top.clone(), top)];
    while let Some((d, modules)) = todo.pop() {
        // A name can hold a slash, so a directory that is none may lead to one; and one
        // keeps its own submodules' in its `modules`.
        if d != modules && bare(&d) {
            let inner = d.join("modules");
            todo.push((inner.clone(), inner));
            let name = d.strip_prefix(&modules).unwrap_or(&d).as_os_str();
            if used.contains(&real(&d)) || skip(&[name.as_bytes(), b"/"].concat()) {
                continue;
            }
            // Its `core.worktree` leads to a directory that is gone.
            let at = Loc {
                cwd: dir.to_path_buf(),
                git_dir: d.clone(),
                work_tree: Some(dir.to_path_buf()),
            };
            let (readable, out, _) = raw_at(
                &at,
                &[
                    "rev-list",
                    "--max-count=1",
                    "--exclude=refs/tags/*",
                    "--all",
                    "--not",
                    "--remotes",
                    "--",
                ],
                &[],
                None,
            )?;
            if !readable || !out.is_empty() {
                left.push(Nested {
                    path: d.as_os_str().as_bytes().to_vec(),
                    kind: Kind::Left { readable },
                });
            }
            continue;
        }
        let Some(rd) = absent(std::fs::read_dir(&d)).map_err(|e| unreadable(&d, &e))? else {
            continue;
        };
        todo.extend(
            rd.flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .map(|e| (e.path(), modules.clone())),
        );
    }
    left.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(left)
}

/// Where the gitfile of the directory `d` leads, resolved; `None` when it has none, or
/// none that is a plain file: opening a FIFO there would hang.
fn gitfile_leads(d: &Path) -> Option<PathBuf> {
    let p = d.join(".git");
    let to = is_regular(&p).then(|| gitfile(&p).ok().flatten())??;
    std::fs::canonicalize(d.join(to)).ok()
}

/// The names changed between `from` and `to`, NUL-separated, under the diff
/// settings `pinned_diff` fixes so a repository's own config cannot move them.
pub fn diff_names(dir: &Path, from: &str, to: &str) -> Res<String> {
    git(
        dir,
        &pinned_diff(&["--name-only", "-z", "--end-of-options", from, to]),
    )
}

/// The `--raw -z` records of the paths changed between `from` and `to`, under the
/// same pinned settings as `diff_names`: `:<old mode> <new mode> <old> <new> <status>`
/// NUL, the name, NUL.
pub fn raw_tree_diff(dir: &Path, from: &str, to: &str) -> Res<String> {
    git(
        dir,
        &pinned_diff(&["--raw", "-z", "--no-abbrev", "--end-of-options", from, to]),
    )
}

/// The names the index differs in from `rev`, NUL-separated, under the same
/// pinned settings as `diff_names`; `env` names the index a hook was given.
pub fn staged_names_from(dir: &Path, rev: &str, env: &[(&str, &str)]) -> Res<Out> {
    raw(
        dir,
        &pinned(
            "diff",
            &["--cached", "--name-only", "-z", "--end-of-options", rev],
        ),
        env,
        None,
    )
}

/// Git's own English, for the callers that read why it stopped; and its own word
/// in the reflog, which the environment could otherwise set to any text.
const REBASE_ENV: [(&str, &str); 2] = [("LC_ALL", "C"), ("GIT_REFLOG_ACTION", "rebase")];

/// Replay `branch`'s commits above `upstream` onto `onto`, in `dir`'s worktree.
pub fn rebase_onto(dir: &Path, onto: &str, upstream: &str) -> Res<Out> {
    subs_kept(&locate(dir)?, &[onto, "HEAD"])?;
    raw(
        dir,
        &["rebase", "--onto", onto, "--end-of-options", upstream],
        &REBASE_ENV,
        None,
    )
}

/// Replay the checked-out branch onto `onto`; as `rebase_onto`, in git's own English.
pub fn rebase(dir: &Path, onto: &str) -> Res<Out> {
    subs_kept(&locate(dir)?, &[onto, "HEAD"])?;
    raw(
        dir,
        &["rebase", "--end-of-options", onto],
        &REBASE_ENV,
        None,
    )
}

/// Merge `commit` into the branch checked out in `dir`'s worktree, always as a merge
/// commit, by git's own strategy whatever git config names, unsigned. A conflict's
/// markers name `commit` as it is given.
pub fn merge(dir: &Path, commit: &str, message: &str) -> Res<Out> {
    let args = [
        "merge",
        "--no-ff",
        "--commit",
        "--no-edit",
        "--no-stat",
        "--no-log",
        "--no-verify",
        "--no-verify-signatures",
        "--no-gpg-sign",
        "--no-autostash",
        "--strategy=ort",
        "-m",
        message,
        commit,
    ];
    let env = [("LC_ALL", "C"), ("GIT_REFLOG_ACTION", "merge")];
    raw(dir, &args, &env, None)
}

/// Drop the state of the merge under way in `dir`'s worktree, and nothing else.
pub fn merge_quit(dir: &Path, shut: &Shut) -> Res<()> {
    shut.run(dir, &["merge", "--quit"], None).map(|_| ())
}

/// Go on with the rebase stopped in `dir`'s worktree, the commit it stopped at made
/// (`replay_commit`), so that git makes none of its own from the index.
pub fn rebase_continue(dir: &Path) -> Res<Out> {
    subs_kept(&locate(dir)?, &["HEAD"])?;
    raw(dir, &["rebase", "--continue"], &REBASE_ENV, None)
}

/// Abandon a rebase in progress, leaving the branch where it started.
pub fn rebase_abort(dir: &Path) -> Res<Out> {
    raw(dir, &["rebase", "--abort"], &REBASE_ENV, None)
}

/// `subs_kept` over every commit a rebase of `tip` onto `onto` replays, not only
/// its ends: a submodule one commit adds and a later one drops is merged too.
pub fn subs_kept_replaying(dir: &Path, onto: &str, tip: &str) -> Res<()> {
    let own = rev_list(dir, &format!("{onto}..{tip}"))?;
    let base = merge_base_opt(dir, onto, tip);
    let revs: Vec<&str> = own.lines().chain(base.as_deref()).chain([onto]).collect();
    subs_kept(&locate(dir)?, &revs)
}

/// Put the checked-out branch, the index and the working tree back to `sha`.
pub fn reset_hard(dir: &Path, sha: &str) {
    let _ = raw(
        dir,
        &[
            "reset",
            "--hard",
            "--no-recurse-submodules",
            "--quiet",
            "--end-of-options",
            sha,
        ],
        &[],
        None,
    );
}

/// Fast-forward the checked-out branch to `commit`, or fail saying why, in git's
/// own English: ship leaves its advice out.
pub fn ff_merge(dir: &Path, commit: &str) -> Res<Out> {
    raw(
        dir,
        &["merge", "--ff-only", "--quiet", "--end-of-options", commit],
        &[("LC_ALL", "C")],
        None,
    )
}

/// The tree `rev` names.
pub fn tree_of(dir: &Path, rev: &str) -> Res<String> {
    git(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{tree}}"),
        ],
    )
}

/// Move `name` to `new`, but only while it still points at `old`; `reason` goes
/// in the reflog; hardened, a fixed word does, as `reason` can hold a caller's
/// text and a reflog swapped for a link after `planted` looked would carry it
/// outside. An empty `old` asks for a ref that does not exist yet.
pub fn update_ref(dir: &Path, name: &str, new: &str, old: &str, reason: &str) -> Res<()> {
    let reason = if hardened().is_some() { "5w" } else { reason };
    git(
        dir,
        &[
            "update-ref",
            "-m",
            reason,
            "--end-of-options",
            name,
            new,
            old,
        ],
    )
    .map(|_| ())
}

/// The empty tree's id, asked of git rather than written down: the hash depends
/// on the repository's object format.
pub fn empty_tree(dir: &Path) -> Res<String> {
    git(dir, &["hash-object", "-t", "tree", "-w", "--stdin"])
}

/// Every review ref with its commit, committer time and message, one record per
/// ref: `refname NUL sha NUL unix-time NUL message \x01`.
pub fn review_refs(dir: &Path) -> Res<String> {
    git(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)%00%(committerdate:unix)%00%(contents)%01",
            "refs/5w/review/",
        ],
    )
}

/// One review ref's commits, oldest first, in the shape `review_refs` returns
/// without the name and with the parents: `sha NUL parents NUL unix-time NUL
/// message \x01`. Each of `not` is
/// excluded: the trunk, because a chain's first event is parented on the commit
/// it submitted and a first-parent walk would otherwise run down the branch, and
/// the task's log ref, because the rounds it holds are over.
pub fn review_log(dir: &Path, name: &str, not: &[&str]) -> Res<String> {
    let mut args = vec![
        "log",
        "--reverse",
        "--first-parent",
        "--format=%H%x00%P%x00%ct%x00%B%x01",
        "--end-of-options",
        name,
    ];
    // `^<rev>` rather than `--not`, which after `--end-of-options` is a name.
    let not: Vec<String> = not.iter().map(|n| format!("^{n}")).collect();
    args.extend(not.iter().map(String::as_str));
    git(dir, &args)
}

/// The name of each review ref, live and finished, a line each: read from the refs
/// alone, so a missing commit does not stop it.
pub fn review_names(dir: &Path) -> Res<String> {
    git(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname)",
            "refs/5w/log/",
            "refs/5w/review/",
        ],
    )
}

/// The commit each review ref, live and finished, points at: a line each,
/// `refname sha`, then for a tag the commit it names.
pub fn review_tips(dir: &Path) -> Res<String> {
    git(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname) %(*objectname)",
            "refs/5w/log/",
            "refs/5w/review/",
        ],
    )
}

/// Every commit on a review ref in the repository, in `review_log`'s shape: one
/// walk of both namespaces rather than one git call per task. `not`, the trunk
/// where there is one, is excluded.
pub fn review_events(dir: &Path, not: Option<&str>) -> Res<String> {
    let not = not.map(|n| format!("^{n}"));
    let mut args = vec![
        "log",
        "--reverse",
        "--first-parent",
        "--format=%H%x00%P%x00%ct%x00%B%x01",
        "--glob=refs/5w/review/",
        "--glob=refs/5w/log/",
        "--end-of-options",
    ];
    args.extend(not.as_deref());
    git(dir, &args)
}

/// Drop `name`, but only while it still points at `old`.
pub fn delete_ref(dir: &Path, name: &str, old: &str) -> Res<()> {
    git(dir, &["update-ref", "-d", "--end-of-options", name, old]).map(|_| ())
}

/// A commit's author: name, email and date, a line each.
pub fn author_of(dir: &Path, commit: &str) -> Res<String> {
    git(
        dir,
        &[
            "log",
            "-1",
            "--format=%an%n%ae%n%aI",
            "--end-of-options",
            commit,
        ],
    )
}

/// The commits of `range`, oldest first, as `git log` walks them.
pub fn log_shas(dir: &Path, range: &str) -> Res<String> {
    git(
        dir,
        &["log", "--reverse", "--format=%H", "--end-of-options", range],
    )
}

/// One commit's whole message.
pub fn message_of(dir: &Path, commit: &str) -> Res<String> {
    git(
        dir,
        &["log", "-1", "--format=%B", "--end-of-options", commit],
    )
}

/// One commit's subject line; `None` when it names no commit.
pub fn subject_opt(dir: &Path, commit: &str) -> Option<String> {
    opt(
        dir,
        &["log", "-1", "--format=%s", "--end-of-options", commit],
    )
}

/// The parents each of `commits` was written with, which a shallow clone's boundary
/// hides from every walk.
pub fn written_parents(dir: &Path, commits: &[String]) -> Res<HashMap<String, Vec<String>>> {
    let parents = |text: &[u8]| {
        String::from_utf8_lossy(text)
            .lines()
            // As git reads them: the lines right after `tree`, and no later one.
            .skip(1)
            .map_while(|l| l.strip_prefix("parent ").map(str::to_string))
            .collect()
    };
    let found = objects(dir, commits)?;
    Ok(found
        .into_iter()
        .map(|(name, (_, text))| (name, parents(&text)))
        .collect())
}

/// Whether this clone's history is cut at a boundary.
pub fn is_shallow(dir: &Path) -> bool {
    opt(dir, &["rev-parse", "--is-shallow-repository"]).as_deref() == Some("true")
}

/// What a symbolic ref points at, as a full ref name.
pub fn symbolic_ref(dir: &Path, name: &str) -> Option<String> {
    opt(dir, &["symbolic-ref", "-q", "--end-of-options", name])
}

/// `given` as git spells it in full; `None` when it names no ref.
pub fn full_ref(dir: &Path, given: &str) -> Option<String> {
    opt(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--symbolic-full-name",
            "--end-of-options",
            given,
        ],
    )
}

/// The blob `rev` holds at `path`, by object id.
pub fn blob_id(dir: &Path, rev: &str, path: &str) -> Option<String> {
    opt(
        dir,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{rev}:{path}"),
        ],
    )
}

/// Whether this repository has any branch at all.
pub fn any_branch(dir: &Path) -> Option<String> {
    opt(
        dir,
        &["for-each-ref", "--count=1", "--format=x", "refs/heads/"],
    )
}

/// Every remote, one a line.
pub fn remotes(dir: &Path) -> Option<String> {
    opt(dir, &["remote"])
}

/// The remote a push hint names: the trunk's own (`branch.<trunk>.remote`), then
/// `remote.pushDefault`, then the only remote that has a url. A remote without
/// a url (a bare `remote.<name>.push` from a global config) is never a target.
pub fn push_remote(dir: &Path, trunk: &str) -> Option<String> {
    let all = remotes(dir)?;
    let known = |r: &str| all.lines().any(|l| l == r);
    let cfg =
        |k: &str| opt(dir, &["config", "--get", "--end-of-options", k]).filter(|v| !v.is_empty());
    if let Some(r) = cfg(&format!("branch.{trunk}.remote")).filter(|r| known(r)) {
        return Some(r);
    }
    if let Some(r) = cfg("remote.pushDefault").filter(|r| known(r)) {
        return Some(r);
    }
    let mut with_url = all
        .lines()
        .filter(|r| cfg(&format!("remote.{r}.url")).is_some());
    let first = with_url.next()?;
    with_url.next().is_none().then(|| first.to_string())
}

/// The commits of `span`, oldest first, with what the trunk already holds cut
/// away when `not` names it.
pub fn rev_list_reverse_not(dir: &Path, span: &str, not: Option<&str>) -> Res<String> {
    let not = not.map(|t| format!("^{t}"));
    let mut args = vec!["rev-list", "--reverse", "--end-of-options", span];
    args.extend(not.as_deref());
    git(dir, &args)
}

/// The commits of `range`, newest first.
pub fn rev_list(dir: &Path, range: &str) -> Res<String> {
    git(dir, &["rev-list", "--end-of-options", range])
}

/// Every commit of `span` as `<sha> <tree> <parent>...\t<subject>`.
pub fn rev_list_shape(dir: &Path, span: &str) -> Res<String> {
    git(
        dir,
        &[
            "rev-list",
            "--format=%H %T %P%x09%s",
            "--end-of-options",
            span,
        ],
    )
}

/// One commit's body — its message past the subject.
pub fn body_of(dir: &Path, commit: &str) -> Option<String> {
    opt(
        dir,
        &["log", "-1", "--format=%b", "--end-of-options", commit],
    )
}

/// The tree git would make of `a` and `b`, conflicts left in it.
///
/// Run in the git directory alone, with no work tree: a merge meeting a
/// submodule looks inside it, and with a work tree git finds it through the
/// `.git` there, which whoever writes the checkout can point at a repository
/// of theirs; without one, git uses the one it keeps under `modules/`.
pub fn merge_tree(dir: &Path, a: &str, b: &str) -> Res<Out> {
    let git_dir = locate(dir)?.git_dir;
    let at = Loc {
        cwd: git_dir.clone(),
        git_dir,
        work_tree: None,
    };
    let (ok, stdout, stderr) = raw_at(
        &at,
        &["merge-tree", "--write-tree", "--end-of-options", a, b],
        &[],
        None,
    )?;
    Ok(Out {
        ok,
        stdout: String::from_utf8_lossy(&stdout).into_owned(),
        stderr,
    })
}

/// Which of the objects named on `input` this repository has, and of what kind.
pub fn object_kinds(dir: &Path, input: &str) -> Res<Out> {
    raw(
        dir,
        &["cat-file", "--batch-check=%(objectname) %(objecttype)"],
        &[],
        Some(input),
    )
}

/// What `path` names in the tree of `rev`, a full sha, links followed within
/// it: its type, id and size. None when there is nothing there, or a link
/// leads out of the tree.
pub fn object_in(dir: &Path, rev: &str, path: &str) -> Option<(String, String, u64)> {
    let query = format!("{rev}:{path}\n");
    let args = ["cat-file", "--follow-symlinks", "--batch-check"];
    let out = raw(dir, &args, &[], Some(&query)).ok()?.stdout;
    // `<oid> <type> <size>`; anything else (`<name> missing`, `symlink <n>`) is none.
    let mut words = out.lines().next()?.split(' ');
    let (oid, kind, size) = (words.next()?, words.next()?, words.next()?);
    (oid.bytes().all(|b| b.is_ascii_hexdigit()) && matches!(kind, "blob" | "tree"))
        .then(|| Some((kind.to_string(), oid.to_string(), size.parse().ok()?)))?
}

/// A blob's bytes, by object id.
pub fn blob(dir: &Path, oid: &str) -> Res<String> {
    git(dir, &["cat-file", "blob", "--end-of-options", oid])
}

/// One commit object as git stores it: its headers, then its message.
pub fn commit_object(dir: &Path, sha: &str) -> Res<String> {
    git(dir, &["cat-file", "commit", "--end-of-options", sha])
}

/// `diff_names`, for a caller that reads a missing end as no names.
pub fn diff_names_opt(dir: &Path, from: &str, to: &str) -> Option<String> {
    opt(
        dir,
        &pinned_diff(&["--name-only", "-z", "--end-of-options", from, to]),
    )
}

/// What HEAD points at, as a full ref name; `None` when it is detached.
pub fn head_ref(dir: &Path) -> Option<String> {
    opt(dir, &["symbolic-ref", "-q", "HEAD"])
}

/// Whether this repository has no main work tree: the repository, found once for
/// the run (`discover`). Asked in a linked worktree of a bare one, git says no.
pub fn is_bare() -> Res<bool> {
    Ok(ctx()?.bare)
}

/// The first-parent line of `commit` that touched `path`, newest first.
pub fn first_parents_of(dir: &Path, commit: &str, path: &str) -> Option<String> {
    opt(
        dir,
        &[
            "rev-list",
            "--first-parent",
            "--end-of-options",
            commit,
            "--",
            path,
        ],
    )
}

/// The first-parent line below `rev`, at most `max` commits of it.
pub fn first_parents_max(dir: &Path, rev: &str, max: usize) -> Option<String> {
    opt(
        dir,
        &[
            "rev-list",
            "--first-parent",
            &format!("--max-count={max}"),
            "--end-of-options",
            rev,
        ],
    )
}

/// Whether `a` and `b` hold the same thing at `path`.
pub fn same_at(dir: &Path, a: &str, b: &str, path: &str) -> bool {
    ok(
        dir,
        &["diff", "--quiet", "--end-of-options", a, b, "--", path],
    )
}

/// `git show <spec>`, for a caller that has built the spec itself.
pub fn show_spec(dir: &Path, spec: &str) -> Option<String> {
    opt(dir, &["show", "--end-of-options", spec])
}

/// The object `spec` names, if this repository has it and it is one object.
pub fn verify(dir: &Path, spec: &str) -> Option<String> {
    opt(
        dir,
        &["rev-parse", "--verify", "--quiet", "--end-of-options", spec],
    )
}

/// A blob's bytes as they are, for a caller that reads the failure.
pub fn blob_raw(dir: &Path, oid: &str) -> Res<Out> {
    raw(
        dir,
        &["cat-file", "blob", "--end-of-options", oid],
        &[],
        None,
    )
}

/// The unmerged index entries for `name`, a stage each.
pub fn unmerged_entries(dir: &Path, name: &str) -> Option<String> {
    opt(dir, &["ls-files", "-u", "--", name])
}

/// The newest commit on `rev`'s first-parent line that touched `path`, short.
pub fn last_touch_short(dir: &Path, rev: &str, path: &str) -> Option<String> {
    opt(
        dir,
        &[
            "log",
            "-1",
            "--first-parent",
            "--format=%h",
            "--end-of-options",
            rev,
            "--",
            path,
        ],
    )
}

/// Write `content` as a blob and return its object id.
pub fn write_blob(dir: &Path, content: &str) -> Res<Out> {
    raw(dir, &["hash-object", "-w", "--stdin"], &[], Some(content))
}

/// Stage what `input` describes, `<mode> <sha>\t<path>` a line.
pub fn update_index_info(dir: &Path, input: &str) -> Res<Out> {
    raw(dir, &["update-index", "--index-info"], &[], Some(input))
}

/// A step against the private index `env` names, its failure read as the
/// caller's own git error.
fn indexed(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Res<String> {
    let o = raw(dir, args, env, None)?;
    if !o.ok {
        return Err(format!("git {}: {}", args.join(" "), o.stderr.trim()));
    }
    Ok(o.stdout.trim().to_string())
}

/// Fill the index `env` names from `rev`'s tree.
pub fn read_tree(dir: &Path, rev: &str, env: &[(&str, &str)]) -> Res<String> {
    indexed(
        dir,
        &[
            "read-tree",
            "--no-recurse-submodules",
            "--end-of-options",
            rev,
        ],
        env,
    )
}

/// Put one entry in that index, as `<mode>,<blob>,<path>`.
pub fn update_index_add(dir: &Path, cacheinfo: &str, env: &[(&str, &str)]) -> Res<String> {
    indexed(
        dir,
        &["update-index", "--add", "--cacheinfo", cacheinfo],
        env,
    )
}

/// Write that index out as a tree.
pub fn write_tree(dir: &Path, env: &[(&str, &str)]) -> Res<String> {
    indexed(dir, &["write-tree"], env)
}

/// `base`'s tree with each named path replaced by a blob of the text given —
/// a tree built without touching any checkout, which `ship --squash` uses to
/// put a queue edit in the landing commit it is about to write. `common` is
/// where the private index goes; it is removed whatever happens. An empty text
/// for a path `base` lacks adds nothing.
pub fn tree_with(dir: &Path, common: &Path, base: &str, files: &[(&str, &str)]) -> Res<String> {
    let index = common.join(format!("5w-tree-index{}", std::process::id()));
    let idx = index.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", idx.as_str())];
    let out = (|| -> Res<String> {
        read_tree(dir, base, &env)?;
        for (name, text) in files {
            // An archive nobody has written yet stays unwritten, as a queue
            // commit leaves it (`store::write`).
            if text.is_empty() && blob_id(dir, base, name).is_none() {
                continue;
            }
            let o = write_blob(dir, text)?;
            if !o.ok {
                return Err(format!("git hash-object: {}", o.stderr.trim()));
            }
            let blob = o.stdout.trim();
            update_index_add(dir, &format!("100644,{blob},{name}"), &env)?;
        }
        write_tree(dir, &env)
    })();
    let _ = std::fs::remove_file(&index);
    out
}

// --- `5w commit`: a commit in a worktree, made for a caller -------------------
//
// Git never opens a worktree file here for its content: `commit` opens each one
// itself, without following a symlink anywhere on its path, and hands git the
// bytes (`hash-object --stdin --no-filters`) and the index entry (`update-index
// --index-info`); the commit is written from the index (`write-tree`,
// `commit-tree`, `update-ref`), which reads no worktree file at all. What git
// still does in the worktree is list it (`status`, which stats files and may
// re-read one only to tell whether it changed) and read its attributes. Every
// such call carries `Shut`: no hook, filter or fsmonitor runs.

/// The hook events a call `5w commit`, `5w wt rebase` or `5w wt merge` makes could fire.
const COMMIT_EVENTS: [&str; 15] = [
    "pre-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "post-index-change",
    "reference-transaction",
    "pre-auto-gc",
    "post-rewrite",
    "post-checkout",
    "pre-rebase",
    "post-merge",
    "pre-merge-commit",
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
];

/// What every call `5w commit` makes runs with: pathspecs read literally, no
/// optional index write, a hooks directory that cannot exist, each hook event
/// switched off (hooks git config defines, `hook.<name>.command`, ignore the
/// directory), no fsmonitor, and every filter driver git config defines
/// emptied, so none runs whatever attributes name it.
pub struct Shut(Vec<String>);

/// What `Shut::every_call` set: arguments every later git call starts with.
static EVERY_CALL: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

impl Shut {
    pub fn new(dir: &Path) -> Res<Shut> {
        let mut v: Vec<String> = [
            "--literal-pathspecs",
            "--no-optional-locks",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ]
        .map(String::from)
        .to_vec();
        for e in COMMIT_EVENTS {
            v.extend(["-c".into(), format!("hook.{e}.enabled=false")]);
        }
        for name in drivers(dir, "filter")? {
            let name = settable("filter", name)?;
            for k in ["clean", "smudge", "process"] {
                v.extend(["-c".into(), format!("filter.{name}.{k}=")]);
            }
            v.extend(["-c".into(), format!("filter.{name}.required=false")]);
        }
        Ok(Shut(v))
    }

    /// `new`, for a rebase: nothing git config names runs or signs under it, and
    /// none of its settings make the rebase another one than asked for. No
    /// branch but the one checked out moves (`rebase.updateRefs`, which `wt
    /// setup` turns on), nothing is stashed, no commit is left out by a reflog
    /// (`forkPoint`), and no editor opens. A message stays as it is
    /// (`commit.cleanup`), and no diff is made for one (`commit.verbose`), which
    /// would run the textconv the caller's attributes name. A merge driver git config defines is
    /// `false`, which fails: a conflict where it would have run, never a merge
    /// that quietly keeps one side.
    pub fn for_rebase(dir: &Path) -> Res<Shut> {
        let Shut(mut v) = Shut::new(dir)?;
        for s in [
            "core.editor=:",
            "sequence.editor=:",
            "commit.verbose=false",
            "commit.status=false",
            "commit.cleanup=verbatim",
            "pull.twohead=ort",
            "commit.gpgSign=false",
            "rebase.backend=merge",
            "rebase.updateRefs=false",
            "rebase.autoStash=false",
            "rebase.autoSquash=false",
            "rebase.forkPoint=false",
            "rebase.rebaseMerges=false",
            "merge.default=text",
        ] {
            v.extend(["-c".into(), s.into()]);
        }
        for name in drivers(dir, "merge")? {
            let name = settable("merge", name)?;
            v.extend(["-c".into(), format!("merge.{name}.driver=false")]);
        }
        Ok(Shut(v))
    }

    /// `for_rebase`, for a merge into the branch checked out in `dir`: no signature
    /// is checked, which runs a program, no file is put through a filter to
    /// compare it (`renormalize`), and the options git config gives merges into
    /// that branch, a strategy's program among them, are none.
    pub fn for_merge(dir: &Path) -> Res<Shut> {
        let Shut(mut v) = Shut::for_rebase(dir)?;
        let head = head_one_level(dir).ok_or("cannot read HEAD")?;
        let branch = head.strip_prefix("refs/heads/").unwrap_or(&head);
        // On git's command line the name would end at it.
        if branch.contains('=') {
            return Err(format!(
                "{} holds a =, and 5w cannot switch off its branch.<name>.mergeOptions; use a branch without one",
                esc_text(branch)
            ));
        }
        for s in [
            "merge.verifySignatures=false",
            "merge.renormalize=false",
            "merge.autoStash=false",
            &format!("branch.{branch}.mergeOptions="),
        ] {
            v.extend(["-c".into(), s.into()]);
        }
        Ok(Shut(v))
    }

    /// From now on, every git call this run makes carries these settings too,
    /// not only those handed a `Shut`: the pre-commit check `5w commit` runs
    /// itself (`lint::run`) makes its own calls in the worktree, and each one
    /// that reads the index would start `core.fsmonitor`. Pathspecs stay as
    /// they are: that check reads `:(top)` magic.
    pub fn every_call(&self) {
        let v = self.0.iter().filter(|a| *a != "--literal-pathspecs");
        let _ = EVERY_CALL.set(v.cloned().collect());
    }

    fn with<'a>(&'a self, args: &[&'a str]) -> Vec<&'a str> {
        self.0
            .iter()
            .map(String::as_str)
            .chain(args.iter().copied())
            .collect()
    }

    fn run(&self, dir: &Path, args: &[&str], input: Option<&[u8]>) -> Res<Vec<u8>> {
        let (ok, out, err) = raw_bytes(dir, &self.with(args), &[], input)?;
        if !ok {
            return Err(format!("git {}: {}", args[0], esc_text(err.trim())));
        }
        Ok(out)
    }
}

/// `git config -z --name-only --get-regexp <pattern>`: the keys, or none when
/// git says so (exit 1). Any other failure is an error: a reader of what could
/// run must not take "could not ask" for "nothing".
fn config_keys(dir: &Path, pattern: &str) -> Res<Vec<Vec<u8>>> {
    let args = ["config", "-z", "--name-only", "--get-regexp", pattern];
    let at = locate(dir)?;
    let mut c = command_at(&at, &args, &[]);
    c.stdin(Stdio::null());
    still_there(&at)?;
    let o = c
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    match o.status.code() {
        Some(0) => Ok(o
            .stdout
            .split(|b| *b == 0)
            .filter(|k| !k.is_empty())
            .map(<[u8]>::to_vec)
            .collect()),
        Some(1) => Ok(Vec::new()),
        _ => Err(format!(
            "git config --get-regexp {pattern}: {}",
            esc_text(String::from_utf8_lossy(&o.stderr).trim())
        )),
    }
}

/// The drivers of `kind` (`filter`, `merge`) git config defines anything for.
pub fn drivers(dir: &Path, kind: &str) -> Res<Vec<Vec<u8>>> {
    let section = format!("{kind}.");
    let mut v: Vec<Vec<u8>> = config_keys(dir, &format!(r"^{kind}\."))?
        .into_iter()
        .filter_map(|k| {
            let k = k.strip_prefix(section.as_bytes())?;
            let dot = k.iter().rposition(|b| *b == b'.')?;
            Some(k[..dot].to_vec())
        })
        .collect();
    v.sort();
    v.dedup();
    Ok(v)
}

/// The driver's name as `-c` can carry it, or a refusal.
fn settable(kind: &str, name: Vec<u8>) -> Res<String> {
    String::from_utf8(name)
        .map_err(|e| e.into_bytes())
        .and_then(|n| match n.contains(['=', '\n', '\0']) {
            true => Err(n.into_bytes()),
            false => Ok(n),
        })
        .map_err(|name| {
            format!(
                "git config defines the {kind} driver {}, whose name 5w cannot switch off on git's command line; the owner renames or removes it",
                esc_bytes(&name)
            )
        })
}

/// The hooks git config defines (`hook.<name>.command` / `.event`), by key.
pub fn config_hooks(dir: &Path) -> Res<Vec<Vec<u8>>> {
    config_keys(dir, r"^hook\..*\.(command|event)$")
}

/// The top of the worktree holding `dir`, found as every call finds it
/// (`locate`); `None` in the git directory itself.
pub fn worktree_top(dir: &Path) -> Res<Option<PathBuf>> {
    Ok(locate(dir)?.work_tree)
}

/// Every change in the worktree at `dir`: `XY <path>` entries, NUL-separated,
/// untracked files each by name, renames as a deletion and an addition, and a
/// submodule only by the commit it has checked out (`no_sub_status`).
pub fn worktree_status(dir: &Path, shut: &Shut) -> Res<Vec<u8>> {
    shut.run(
        dir,
        &[
            "status",
            "--porcelain",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            no_sub_status(dir),
        ],
        None,
    )
}

/// Every path tracked or untracked-and-not-ignored in the worktree at `dir`,
/// NUL-separated. Reads the index and the directories, no file's content.
pub fn worktree_paths(dir: &Path, shut: &Shut) -> Res<Vec<u8>> {
    shut.run(
        dir,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
        None,
    )
}

/// The attribute `attr` (`filter`, `merge`) of each path on `paths` (NUL-separated),
/// as `(path, value)`: `unspecified`, `set`, `unset` or a driver's name.
pub fn attrs(dir: &Path, shut: &Shut, attr: &str, paths: &[u8]) -> Res<Vec<(Vec<u8>, Vec<u8>)>> {
    let out = shut.run(dir, &["check-attr", "-z", "--stdin", attr], Some(paths))?;
    let f: Vec<&[u8]> = out.split(|b| *b == 0).collect();
    Ok(f.as_chunks::<3>()
        .0
        .iter()
        .map(|[path, _, value]| (path.to_vec(), value.to_vec()))
        .collect())
}

/// The index of the worktree at `dir`: `<mode> <oid> <stage>\t<path>`, NUL-separated.
pub fn index_z(dir: &Path, shut: &Shut) -> Res<Vec<u8>> {
    shut.run(dir, &["ls-files", "-s", "-z"], None)
}

/// The names staged in the worktree at `dir` against its HEAD, NUL-separated.
pub fn staged_z(dir: &Path, shut: &Shut) -> Res<Vec<u8>> {
    shut.run(
        dir,
        &[
            "diff",
            "--cached",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
        ],
        None,
    )
}

/// Write what `file` holds as a blob, streamed, as it is: no filter, no
/// attribute read, no path.
pub fn hash_file(dir: &Path, shut: &Shut, file: std::fs::File) -> Res<String> {
    let at = locate(dir)?;
    let args = ["hash-object", "-w", "--stdin", "--no-filters"];
    planted(true)?;
    let mut c = command_at(&at, &shut.with(&args), &[]);
    c.stdin(Stdio::from(file));
    let (ok, out, err) = run_at(&at, c, None)?;
    if !ok {
        return Err(format!("git hash-object: {}", esc_text(err.trim())));
    }
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// Write `bytes` as a blob, as they are.
pub fn hash_bytes(dir: &Path, shut: &Shut, bytes: &[u8]) -> Res<String> {
    let out = shut.run(
        dir,
        &["hash-object", "-w", "--stdin", "--no-filters"],
        Some(bytes),
    )?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// Set index entries as `input` gives them, `<mode> <oid>\t<path>` NUL-separated
/// (mode 0 removes the path): no file is read.
pub fn index_info(dir: &Path, shut: &Shut, input: &[u8]) -> Res<()> {
    shut.run(dir, &["update-index", "-z", "--index-info"], Some(input))
        .map(|_| ())
}

/// Put the index of the worktree at `dir` back to its HEAD. No file is written, nor
/// read: an entry that stays keeps what git knew of its file.
pub fn index_to_head(dir: &Path, shut: &Shut) -> Res<()> {
    shut.run(dir, &["read-tree", "--reset", "HEAD"], None)
        .map(|_| ())
}

/// The commit `of` again, on `parent` with `tree`: its author, encoding and message
/// byte for byte, as `git commit` would not leave them, unsigned.
pub fn replay_commit(dir: &Path, shut: &Shut, of: &str, tree: &str, parent: &str) -> Res<String> {
    let raw = shut.run(dir, &["cat-file", "commit", of], None)?;
    let end = find(&raw, b"\n\n").ok_or_else(|| format!("{of} holds no commit message"))?;
    let kept = |name: &[u8]| {
        raw[..end]
            .split(|b| *b == b'\n')
            .find(|l| l.starts_with(name))
            .map(|l| [l, b"\n"].concat())
            .unwrap_or_default()
    };
    let who = shut.run(dir, &["var", "GIT_COMMITTER_IDENT"], None)?;
    let new = [
        format!("tree {tree}\nparent {parent}\n").into_bytes(),
        kept(b"author "),
        b"committer ".to_vec(),
        who.trim_ascii_end().to_vec(),
        b"\n".to_vec(),
        kept(b"encoding "),
        raw[end + 1..].to_vec(),
    ]
    .concat();
    let args = ["hash-object", "-t", "commit", "-w", "--stdin"];
    let out = shut.run(dir, &args, Some(&new))?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// Move the detached HEAD of the worktree at `dir` from `old` to `new`, as a rebase
/// going on does.
pub fn move_head(dir: &Path, shut: &Shut, new: &str, old: &str) -> Res<()> {
    let msg = "rebase (continue)";
    let args = ["update-ref", "--no-deref", "-m", msg, "HEAD", new, old];
    shut.run(dir, &args, None).map(|_| ())
}

/// The index of the worktree at `dir` written out as a tree.
pub fn index_tree(dir: &Path, shut: &Shut) -> Res<String> {
    let out = shut.run(dir, &["write-tree"], None)?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// The ref HEAD of the worktree at `dir` names, one level: not what that ref
/// names in turn. Read from HEAD itself where git cannot say (older than 2.45).
pub fn head_one_level(dir: &Path) -> Option<String> {
    if let Some(r) = opt(dir, &["symbolic-ref", "-q", "--no-recurse", "HEAD"]) {
        return Some(r);
    }
    let head = crate::util::read_nofollow(&locate(dir).ok()?.git_dir.join("HEAD")).ok()?;
    head.strip_prefix("ref: ")
        .map(|r| r.trim_end().to_string())
        .filter(|r| r != "refs/heads/.invalid")
}

/// Move `refs/heads/<branch>` itself (never a ref it points to) from `old` to
/// `new`, refused by git if it moved meanwhile. The reflog message is fixed
/// text, never the caller's: git appends it to the reflog file, and a reflog
/// path the caller swapped for a link would carry it outside the repository
/// (`refuse_linked_ref` refuses that, but only before the write).
pub fn move_branch(
    dir: &Path,
    shut: &Shut,
    branch: &str,
    new: &str,
    old: &str,
    reason: &'static str,
) -> Res<()> {
    let name = format!("refs/heads/{branch}");
    shut.run(
        dir,
        &[
            "update-ref",
            "--no-deref",
            "-m",
            reason,
            "--end-of-options",
            &name,
            new,
            old,
        ],
        None,
    )
    .map(|_| ())
}

/// Whether git run with `args` writes a ref, a reflog, an object or the index.
/// The subcommand is what follows the leading options; one not known to only
/// read counts as a write.
fn writes(args: &[&str]) -> bool {
    let mut it = args.iter();
    let sub = loop {
        match it.next() {
            Some(&"-c") => {
                it.next();
            }
            Some(a) if a.starts_with('-') => {}
            Some(a) => break *a,
            None => return false,
        }
    };
    match sub {
        "hash-object" => args.contains(&"-w"),
        "worktree" => it.next() != Some(&"list"),
        "config" | "rev-parse" | "log" | "rev-list" | "cat-file" | "ls-files" | "diff"
        | "symbolic-ref" | "status" | "merge-base" | "show" | "for-each-ref" | "ls-tree"
        | "check-ref-format" | "show-ref" | "remote" | "diff-tree" | "diff-index"
        | "check-ignore" | "check-attr" | "patch-id" | "var" | "version" | "submodule" => false,
        _ => true,
    }
}

/// Hardened, before each call that writes: refuse a symlink a caller planted
/// where git writes (`planted_in`). A FIFO is looked for once, before the first
/// git call of all (`discover_listed`), and here again.
fn planted(write: bool) -> Res<()> {
    if !write || hardened().is_none() {
        return Ok(());
    }
    planted_in(&ctx()?.common, true)
}

/// The same, asked by a command before it changes anything itself, so that it
/// is not refused halfway at its first git write.
pub fn refuse_planted() -> Res<()> {
    planted(true)
}

/// Refuse what a caller planted in the common git directory: a sandbox leaves
/// it writable but for `config`, `hooks` and `worktrees`. A FIFO directly in
/// it, or anything but a file or directory under `refs`, `logs`, `reftable`,
/// `info`, `objects/info` or a rebase's own state, or as the index over all
/// packs: git waits on one forever.
/// So is a link to such a thing, or to a directory in place of a walked one,
/// where one could be. With `write`, a symlink
/// at any of those too, or as the object store or directly in it: git follows
/// it and writes outside the repository, a commit message of the caller's
/// included (`MERGE_MSG`). Every entry directly in the directory is asked of,
/// not a list of names, as git and 5w keep more files there than a list would
/// hold; but for the protected ones, which a sandbox may mount a stub or
/// `/dev/null` over, `lfs` and `rr-cache`, which git does not write (rerere is
/// off, `git_cmd`) and some link elsewhere on purpose, and Emacs's lock links
/// (`.#<name>`). A directory that cannot be listed is refused: git
/// passes through one it can only search. Check-then-use, as
/// `refuse_linked_ref`.
fn planted_in(common: &Path, write: bool) -> Res<()> {
    use std::os::unix::fs::FileTypeExt;
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let cannot = |p: &Path, e: std::io::Error| {
        format!(
            "{}: {e}; 5w looks through it for symlinks before git runs — make it readable, then run again",
            esc_path(p)
        )
    };
    let list = |p: &Path| -> Res<Vec<PathBuf>> {
        let mut all = Vec::new();
        match std::fs::read_dir(p) {
            Err(e) if gone(&e) => {}
            Err(e) => return Err(cannot(p, e)),
            Ok(dir) => {
                for e in dir {
                    all.push(e.map_err(|e| cannot(p, e))?.path());
                }
            }
        }
        Ok(all)
    };
    let mut todo: Vec<(PathBuf, bool)> = list(common)?
        .into_iter()
        .filter(|p| {
            let n = p.file_name().unwrap_or_default();
            !n.as_encoded_bytes().starts_with(b".#")
                && ![
                    "config",
                    "config.lock",
                    "config.worktree",
                    "hooks",
                    "worktrees",
                    "lfs",
                    "rr-cache",
                ]
                .iter()
                .any(|k| n == *k)
        })
        .map(|p| (p, true))
        .collect();
    for p in ["info", "pack/multi-pack-index", "pack/multi-pack-index.d"] {
        todo.push((common.join("objects").join(p), false));
    }
    while let Some((p, top)) = todo.pop() {
        // Gone since it was listed: another git run took its lock back.
        let t = match p.symlink_metadata() {
            Err(e) if gone(&e) => continue,
            Err(e) => return Err(cannot(&p, e)),
            Ok(m) => m.file_type(),
        };
        let walked = !top
            || [
                "refs",
                "logs",
                "reftable",
                "info",
                "rebase-merge",
                "rebase-apply",
                "sequencer",
            ]
            .iter()
            .any(|k| p == common.join(k));
        if t.is_symlink() {
            // A read passes a link to a file, or to nothing.
            let to = p.metadata().map(|m| m.file_type());
            if write || to.is_ok_and(|t| !t.is_file() && (walked || !t.is_dir())) {
                return Err(format!(
                    "{} is a symlink; 5w lets git write in the git directory only through real files and directories — remove the link (if you put it there, put what it points at in its place), then run again",
                    esc_path(&p)
                ));
            }
        } else if t.is_dir() {
            if walked {
                todo.extend(list(&p)?.into_iter().map(|p| (p, false)));
            }
        // Directly in it a socket is git's own (`fsmonitor--daemon.ipc`).
        } else if t.is_fifo() || (!top && !t.is_file()) {
            return Err(format!(
                "{} is not a regular file (a FIFO, socket or device); remove it, then run again",
                esc_path(&p)
            ));
        }
    }
    if write {
        refuse_linked_objects(common)?;
    }
    Ok(())
}

/// Refuse a symlink anywhere on the way to the ref `name` (`refs/heads/x`)
/// under the common git directory `common`, or to its reflog
/// (`logs/refs/heads/x`), the leaf included: git writes both through any
/// link it finds there, so a link planted under `refs/heads` would move
/// another repository's branch, and one under `logs` would append to a file
/// outside the repository. A leaf that is there but no regular file is refused
/// too: git would wait on a FIFO forever, with the caller's entries staged. A
/// missing component ends the walk (git creates it as a directory). Checked
/// before git writes, so a link put there between the check and the write is
/// not seen: the README's *Committing from a sandbox* says so. `planted` asks
/// the same of every ref, before any git call that writes one.
pub fn refuse_linked_ref(common: &Path, name: &str) -> Res<()> {
    for rel in [name.to_string(), format!("logs/{name}")] {
        let leaf = Path::new(&rel).components().count().saturating_sub(1);
        let mut at = common.to_path_buf();
        for (i, c) in Path::new(&rel).components().enumerate() {
            let std::path::Component::Normal(c) = c else {
                return Err(format!("{} is not a plain ref name", esc_text(name)));
            };
            at.push(c);
            match at.symlink_metadata() {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(format!(
                        "{} is a symlink; 5w writes a ref and its reflog only through real directories — remove the link (if you put it there, put what it points at in its place), then run again",
                        esc_path(&at)
                    ));
                }
                Ok(m) if i == leaf && !m.file_type().is_file() => {
                    return Err(format!(
                        "{} is not a regular file (a FIFO, socket, device or directory); remove it, then run again",
                        esc_path(&at)
                    ));
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    }
    Ok(())
}

/// Refuse a symlink as the object store under `common`, or as anything directly
/// in it: the `objects/<xx>` fan-out directories git writes loose objects to,
/// and `pack`, where a blob over `core.bigFileThreshold` is streamed instead.
/// Through a link, a blob of the caller's would be written outside the
/// repository. Check-then-use, as `refuse_linked_ref`.
pub fn refuse_linked_objects(common: &Path) -> Res<()> {
    let objects = common.join("objects");
    let link = |p: &Path| {
        format!(
            "{} is a symlink; 5w writes objects only through real directories — remove the link (if you put it there, put what it points at in its place), then run again",
            esc_path(p)
        )
    };
    let m = objects
        .symlink_metadata()
        .map_err(|e| format!("{}: {e}", esc_path(&objects)))?;
    if m.file_type().is_symlink() {
        return Err(link(&objects));
    }
    let dir = std::fs::read_dir(&objects).map_err(|e| format!("{}: {e}", esc_path(&objects)))?;
    for e in dir {
        let e = e.map_err(|e| format!("{}: {e}", esc_path(&objects)))?;
        if e.file_type().is_ok_and(|t| t.is_symlink()) {
            return Err(link(&e.path()));
        }
    }
    Ok(())
}

/// The version-control system's own version line, for a bug report; a fixed
/// string when it cannot be asked. The only operation that needs no repository.
pub fn version() -> String {
    outside_any_repository()
        .arg("--version")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "git unknown".into())
}

/// Git run from `/`, where no repository is found that whoever writes the
/// checkout could have put there, with none named by the environment either.
fn outside_any_repository() -> Command {
    let mut c = git_cmd();
    c.current_dir("/");
    for k in SCOPE {
        c.env_remove(k);
    }
    c.env("GIT_CEILING_DIRECTORIES", "/").stdin(Stdio::null());
    c
}

#[cfg(test)]
mod tests {
    use super::busy;
    use super::esc_text;
    use super::unrecordable;
    use super::writes;
    use std::path::Path;
    #[test]
    fn a_git_call_that_writes_is_told_past_its_options() {
        assert!(writes(&["update-ref", "-d", "x"]));
        assert!(writes(&[
            "-c",
            "status=log",
            "--literal-pathspecs",
            "commit"
        ]));
        assert!(writes(&["hash-object", "-w"]) && !writes(&["hash-object", "--stdin"]));
        assert!(writes(&["worktree", "add"]) && !writes(&["worktree", "list"]));
        assert!(!writes(&["-c", "update-ref=x", "status"]) && writes(&["unheard-of"]));
    }
    #[test]
    fn a_busy_worktree_is_named_in_one_line() {
        let raw =
            "git worktree remove /w/a: error: failed to delete '/w/a': Device or resource busy"
                .to_string();
        let one = busy("/w/a", raw);
        assert!(
            one.contains("running agent") && one.contains("retry"),
            "{one}"
        );
        assert!(!one.contains('\n'));
        let other = "git worktree remove /w/a: fatal: not a working tree".to_string();
        assert_eq!(busy("/w/a", other.clone()), other);
    }
    #[test]
    fn a_sandbox_stub_is_not_a_change_and_a_file_is() {
        // What a sandbox mounts over a stub path.
        assert!(unrecordable(Path::new("/dev/null")));
        let dir = std::env::temp_dir().join(format!("5w-unrecordable-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let empty = dir.join("empty");
        std::fs::write(&empty, "").unwrap();
        assert!(!unrecordable(&empty));
        assert!(!unrecordable(&dir));
        // A link to a device is a link: git records it.
        let link = dir.join("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink("/dev/null", &link).unwrap();
        assert!(!unrecordable(&link));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn error_text_keeps_its_words_and_loses_its_controls() {
        assert_eq!(
            esc_text("fatal: empty filename in tree entry\n"),
            "fatal: empty filename in tree entry\\n"
        );
        assert_eq!(esc_text("a\x1b[2Kb\u{202e}c"), "a\\x1b[2Kb\\u{202e}c");
        assert_eq!(
            esc_text("a\u{61c}b\u{2028}c\u{2029}d"),
            "a\\u{61c}b\\u{2028}c\\u{2029}d"
        );
    }
}
