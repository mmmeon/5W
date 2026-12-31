//! Keeping a project's 5W current: the version it requires, and the files 5W
//! installed into it.
//!
//! A project pins the oldest 5W it works with (`requires` in `.5w.toml`); a
//! binary older than that refuses with the version to get, instead of failing
//! on some config key it does not know. Files `init` and `hook install` write
//! carry the version that wrote them, so `doctor` can say they are stale and
//! `update-files` can refresh them — as an ordinary change to review.

use crate::bail;
use crate::git;
use crate::store::Repo;
use crate::util::Res;
use crate::within::{Above, Dir};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const PROTOCOL_TEMPLATE: &str = include_str!("../templates/PROTOCOL.md");
const PRE_RECEIVE: &str = include_str!("../ci/pre-receive");
pub const HOOK_MARK: &str = "# installed by 5w";
const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
/// The key release sums are signed with, as the repository ships it, and the
/// fingerprint of its signing subkey — the one ci/install-5w.sh pins.
const SIGNING_KEY: &str = include_str!("../SIGNING_KEY.asc");
const SIGNING_FPR: &str = "1125DC32ECA09CA21A1810DE3491A839212CC7DB";
/// Download ceilings: SHA256SUMS and its signature are a few hundred bytes, a
/// binary about 1 MB.
const SMALL: u64 = 64 * 1024;
const BINARY: u64 = 32 * 1024 * 1024;

pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let mut it = s.trim().trim_start_matches('v').split('.');
    let v = (
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    );
    it.next().is_none().then_some(v)
}

/// A `requires` this 5w is too old for.
pub fn newer_than_this(required: &str) -> bool {
    parse_version(required).is_some_and(|want| parse_version(VERSION) < Some(want))
}

/// Refuse to run against a project that needs a newer 5w.
pub fn check_requires(required: &str) -> Res<()> {
    let Some(want) = parse_version(required) else {
        bail!("config: requires must be a version like \"0.1.2\", not {required:?}")
    };
    let have = parse_version(VERSION).expect("own version parses");
    if have < want {
        bail!(
            "this project requires 5w {required} or later; this is {VERSION}; get it: {RELEASES}/tag/v{required}"
        );
    }
    Ok(())
}

/// PROTOCOL.md as this version writes it: the template, stamped.
pub fn protocol_text() -> String {
    format!("<!-- 5w {VERSION} protocol -->\n{PROTOCOL_TEMPLATE}")
}

/// The version stamped in a file 5w wrote, if any.
fn stamp(text: &str, marker: &str) -> Option<String> {
    text.lines().take(3).find_map(|l| {
        let rest = l.split("5w ").nth(1)?;
        let mut words = rest.split_whitespace();
        let v = words.next()?;
        (words.next() == Some(marker)).then(|| v.to_string())
    })
}

/// Why `update-files` will not replace the PROTOCOL.md that is there. It can
/// prove its own text is the newer one only when the file says it came from an
/// older 5w. A stamp equal to this version is a build of the same version
/// carrying a different template — this repository's own build against a
/// released one — and no stamp is a hand edit; either could be the newer text,
/// and a silent overwrite loses whichever it is.
fn undatable(have: &str, want: &str) -> Option<String> {
    let moved = changed(have, want);
    match stamp(have, "protocol").as_deref() {
        Some(v) if parse_version(v) < parse_version(VERSION) => None,
        Some(v) if v == VERSION => Some(format!(
            "PROTOCOL.md here is stamped {VERSION}, as this 5w is, but its text differs ({moved}) — this 5w cannot tell which is newer; `5w update-files --force` replaces it"
        )),
        Some(v) => Some(format!(
            "PROTOCOL.md here is from 5w {v} and this is {VERSION}: replacing it would go backwards ({moved}) — install {v}, or `5w update-files --force`"
        )),
        None => Some(format!(
            "PROTOCOL.md here carries no 5w stamp, so this 5w cannot tell whether its own text is newer ({moved}) — `5w update-files --force` replaces it"
        )),
    }
}

/// What replacing `have` with `want` would move, for a refusal to name: lines
/// one holds and the other does not, blank ones left out.
fn changed(have: &str, want: &str) -> String {
    let count = |a: &str, b: &str| {
        let keep: std::collections::HashSet<&str> = b.lines().collect();
        a.lines()
            .filter(|l| !l.trim().is_empty() && !keep.contains(l))
            .count()
    };
    format!("-{} +{} lines", count(have, want), count(want, have))
}

pub fn hook_script(repo: &Repo, kind: &str) -> String {
    if kind == "pre-receive" {
        let (shebang, rest) = PRE_RECEIVE.split_once('\n').unwrap_or((PRE_RECEIVE, ""));
        return format!("{shebang}\n# 5w {VERSION} hook\n{rest}");
    }
    // Each name one single-quoted shell word, whatever it holds.
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    format!(
        "#!/bin/sh\n{HOOK_MARK} — checks queue edits against PROTOCOL.md\n# 5w {VERSION} hook\n\
         if command -v 5w >/dev/null 2>&1; then\n  exec 5w lint --staged\nfi\n\
         if git diff --cached --name-only | grep -qx -e {} -e {}; then\n  \
         echo '5w is not installed: this queue edit is unchecked. Follow PROTOCOL.md.' >&2\nfi\nexit 0\n",
        quote(&repo.cfg.file),
        quote(&repo.cfg.archive)
    )
}

/// Where a hook of `kind` goes, and whose directory that is.
pub struct HookAt {
    /// The hook as `core.hooksPath` (or git's own hooks directory) spells it,
    /// for messages.
    pub path: PathBuf,
    /// The checkout, worktree or git directory it lies in, resolved, and the
    /// hook's place below it: `core.hooksPath` pointing into the tree
    /// (`.githooks`, `.husky`) or into `.git` outside `<common>/hooks`, or a link
    /// of the owner's that leads there. Whoever runs 5w may write what is below,
    /// so no link is followed there. None: the owner's all the way
    /// (`<common>/hooks`, or a path outside every checkout), where a hook may be a
    /// link on purpose.
    root: Option<(PathBuf, PathBuf)>,
    /// The hook itself is a link in the owner's place, wherever it leads.
    linked: bool,
}

impl HookAt {
    pub fn new(repo: &Repo, kind: &str) -> Res<HookAt> {
        // `core.hooksPath` read as written and made absolute by its text alone
        // (`..` taken lexically): git's own answer resolves symlinks, so a
        // linked `.githooks` would read as wherever it points. The hook goes
        // where this text says, and that is the path judged below.
        let trees = git::worktrees(&repo.primary)?;
        let dir = match git::hooks_path_config(&repo.primary) {
            Some(p) => {
                let p = PathBuf::from(p);
                let p = match p.is_absolute() {
                    true => p,
                    false => Self::base(repo, kind, &trees)?.join(p),
                };
                let mut d = PathBuf::new();
                for c in p.components() {
                    match c {
                        std::path::Component::ParentDir => {
                            d.pop();
                        }
                        std::path::Component::CurDir => {}
                        c => d.push(c),
                    }
                }
                d
            }
            // Not git's own answer, which hides where a linked folder leads.
            None => repo.common.join("hooks"),
        };
        let path = dir.join(kind);
        // Which tree the path lies in is decided from the top down, a part at a time
        // as the kernel does, following links: the first checkout, worktree or git
        // directory it comes into is the root, the rest being what a caller may have
        // planted links in. A path that reaches a checkout through a link above it
        // (a linked home, `/tmp` on macOS, a link at the hook or its folder) lands
        // in that checkout all the same.
        // The worktree root folder too, ahead of every worktree below it: a
        // worktree replaced by a link (or gone, its place taken by one) is
        // then a link below a root, which `judge` refuses, not a root of its own.
        let mut roots = vec![
            repo.primary.clone(),
            repo.common.clone(),
            repo.wt_root_named().0,
        ];
        roots.extend(trees.into_iter().map(|w| w.path));
        let roots: Vec<PathBuf> = roots.iter().filter_map(|r| r.canonicalize().ok()).collect();
        // Only `<common>/hooks` is the owner's: the rest of `.git` (`.git/5w`
        // among it) is written by the caller.
        let common = repo.common.canonicalize();
        let common = common.unwrap_or_else(|_| repo.common.clone());
        let owner = common.join("hooks");
        let from = match path.strip_prefix(&repo.common) {
            Ok(rel) => common.join(rel),
            Err(_) => path.clone(),
        };
        let (root, linked) = Self::place(&from, &roots, &owner);
        Ok(HookAt { path, root, linked })
    }

    /// Where a relative `core.hooksPath` starts from for a hook of `kind`. Git reads it
    /// from the top of the worktree a commit runs in: the primary checkout's stands for
    /// all. A bare repository has none, so there it is the worktree 5w stands in, else
    /// the trunk's, else the first still in place. `pre-receive` runs in the repository itself.
    fn base(repo: &Repo, kind: &str, trees: &[git::Worktree]) -> Res<PathBuf> {
        if !repo.bare || kind == "pre-receive" {
            return Ok(repo.primary.clone());
        }
        // The first is the bare directory.
        let live: Vec<_> = trees.iter().skip(1).filter(|w| w.path.exists()).collect();
        if let Some(w) = Self::stands_in(repo, &live)? {
            return Ok(w.path.clone());
        }
        // Not one whose recorded place now holds something else, a link or another
        // repository: the hook would be written there.
        let sound = git::sound_worktrees()?;
        let live: Vec<_> = live
            .into_iter()
            .filter(|w| sound.contains(&git::lexical(&w.path)))
            .collect();
        let trunk = |w: &&&git::Worktree| w.branch.as_deref() == Some(&repo.trunk);
        let at = live.iter().find(trunk).or(live.first());
        Ok(at.map_or(repo.primary.clone(), |w| w.path.clone()))
    }

    /// Which of a bare repository's worktrees `live` 5w stands in: the nearest going up,
    /// by real paths, as git lists one as recorded, which can lead through a link. One git
    /// has no record of, moved say, is refused, not taken for another; `git::toplevel`
    /// answers for none that was moved.
    fn stands_in<'a>(repo: &Repo, live: &[&'a git::Worktree]) -> Res<Option<&'a git::Worktree>> {
        let real = |p: &Path| p.canonicalize().ok();
        let (Some(cwd), Some(common)) = (real(&repo.cwd), real(&repo.common)) else {
            return Ok(None);
        };
        for top in cwd.ancestors() {
            if let Some(w) = live.iter().find(|w| real(&w.path).as_deref() == Some(top)) {
                return Ok(Some(w));
            }
            // Not before the list: a worktree can lie inside the bare directory.
            if top == common {
                return Ok(None);
            }
            let dotgit = top.join(".git");
            let named = match dotgit.is_file() {
                true => git::gitfile(&dotgit)?.map(|n| top.join(n)),
                false => None,
            };
            if real(named.as_ref().unwrap_or(&dotgit)).as_ref() == Some(&common) {
                return Ok(None);
            }
            if named.is_some() {
                bail!(
                    "git has no record of a worktree at {}; if it was moved, run `git worktree repair` in it",
                    git::esc_path(top)
                );
            }
        }
        Ok(None)
    }

    /// `path` walked to the first of `roots` it comes into outside `owner`, with what
    /// is left of it below that root; and whether its last part is a link met before.
    fn place(path: &Path, roots: &[PathBuf], owner: &Path) -> (Option<(PathBuf, PathBuf)>, bool) {
        use std::path::Component;
        let parts = |p: &Path| -> Vec<PathBuf> {
            let part = |c: Component| PathBuf::from(c.as_os_str());
            p.components().rev().map(part).collect()
        };
        let (mut at, mut left) = (PathBuf::new(), parts(path));
        let (mut links, mut whole, mut linked) = (0, true, false);
        while let Some(part) = left.pop() {
            match part.components().next() {
                Some(Component::ParentDir) => {
                    at.pop();
                    continue;
                }
                Some(Component::Normal(_) | Component::RootDir) => at.push(&part),
                _ => continue,
            }
            // As the disk spells it: one that takes no notice of case has the root
            // under more names than one.
            if fs::read_link(&at).is_err()
                && let Ok(real) = at.canonicalize()
                && roots.contains(&real)
            {
                at = real;
            }
            let rest: PathBuf = left.iter().rev().collect();
            // The outermost, so that a link anywhere below it is seen.
            let root = roots
                .iter()
                .filter(|r| at.starts_with(r))
                .min_by_key(|r| r.as_os_str().len());
            let owners = (owner.starts_with(&at) || at.starts_with(owner))
                && git::lexical(&at.join(&rest)).starts_with(owner);
            if let Some(r) = root
                && !owners
            {
                let below = at.strip_prefix(r).unwrap_or(&at);
                // A plain join would end an empty rest with a slash.
                let rel = below.components().chain(rest.components()).collect();
                return (Some((r.clone(), rel)), linked);
            }
            if let Ok(to) = fs::read_link(&at) {
                links += 1;
                // A loop: `target` and `read` say so.
                if links > 40 {
                    break;
                }
                linked |= whole && left.is_empty();
                at.pop();
                left.extend(parts(&to));
            }
            whole &= !left.is_empty();
        }
        (None, linked)
    }

    /// In the owner's place (`<common>/hooks`, or outside every checkout and
    /// the git directory), or a link there: the one who set it up is the owner.
    pub fn owners(&self) -> bool {
        self.root.is_none() || self.linked
    }

    /// The hook as a message names it: as configured, or, where that is a link into
    /// a checkout, the file it leads to, which is what is wrong there.
    fn shown(&self) -> PathBuf {
        match self.root.is_some() && self.linked {
            true => self.real(),
            false => self.path.clone(),
        }
    }

    /// The hook's place for reading and writing: below the resolved root, so
    /// no link above it is followed a second time.
    pub fn real(&self) -> PathBuf {
        match &self.root {
            Some((r, rel)) => r.join(rel),
            None => self.path.clone(),
        }
    }

    /// In a checkout or the git directory, refuse a symlink at the hook's path
    /// or on the way to it below the root, and anything there but a regular
    /// file.
    pub fn judge(&self) -> Res<()> {
        let Some((root, rel)) = &self.root else {
            return Ok(());
        };
        if rel
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        {
            bail!(
                "{} leads into {} by a path with `..` in it, which 5w does not follow there — link to the hook's plain path",
                self.path.display(),
                root.display()
            );
        }
        crate::util::refuse_linked_dirs(root, &rel.to_string_lossy())?;
        let (real, shown) = (self.real(), self.shown());
        // To remove, the hook as configured: what a link of the owner's leads to
        // may be a folder of the checkout, or all of it.
        let (p, q) = (shown.display(), crate::util::shell_path(&self.path));
        self.not_a_dir()?;
        match fs::symlink_metadata(&real) {
            Ok(m) if m.file_type().is_symlink() => bail!(
                "{p} is a symlink in a checkout, the worktree root or the git directory, which 5w neither reads nor writes through — call 5w from the script it points at, or remove the hook (`rm {q}`)"
            ),
            Ok(m) if m.is_dir() => {
                let rm = if self.linked { "rm" } else { "rm -r" };
                bail!("{p} is a directory, not a regular file — remove the hook (`{rm} {q}`)")
            }
            Ok(m) if !m.is_file() => {
                bail!("{p} is not a regular file (a FIFO or device?) — remove the hook (`rm {q}`)")
            }
            Ok(_) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => bail!("cannot read {p}: {e}"),
        }
    }

    /// Something that is not a folder where the hooks folder should be.
    fn not_a_dir(&self) -> Res<()> {
        let Some((root, _)) = &self.root else {
            return Ok(());
        };
        let real = self.real();
        for a in real
            .ancestors()
            .skip(1)
            .take_while(|a| *a != root.as_path())
        {
            if fs::symlink_metadata(a).is_ok_and(|m| !m.is_dir()) {
                let rm = if self.linked { &self.path } else { a };
                let (p, q) = (self.path.display(), crate::util::shell_path(rm));
                let a = a.display();
                bail!(
                    "{p} cannot be used: {a} is not a directory (a file or FIFO?) — remove what is in the way (`rm {q}`)"
                );
            }
        }
        Ok(())
    }

    /// For `doctor`: why 5w leaves a hook that is there as it is, in plain
    /// words and not as a fault: None when there is none, or it is fine. A
    /// link is only ever looked at, never read, so whether the script it points
    /// at calls 5w cannot be said.
    pub fn skipped(&self, kind: &str) -> Option<String> {
        let left = |e: String| format!("the {kind} hook is left as it is: {e}");
        let (root, rel) = self.root.as_ref()?;
        let shown = self.shown();
        let p = shown.display();
        if let Err(e) = crate::util::refuse_linked_dirs(root, &rel.to_string_lossy()) {
            return Some(left(e));
        }
        if let Err(e) = self.not_a_dir() {
            return Some(left(e));
        }
        let m = fs::symlink_metadata(self.real()).ok()?;
        if m.file_type().is_symlink() {
            return Some(format!(
                "the {kind} hook {p} is a symlink in a checkout, the worktree root or the git directory: 5w does not read or write through it, so leaves it as it is and cannot tell whether it calls 5w (if it does, nothing to do; for 5w to keep it current, replace the link with a file and `5w hook install`)"
            ));
        }
        self.judge().err().map(left)
    }

    /// The hook's bytes, None only when there is none: one that is there and
    /// cannot be read (or is not a regular file) is refused, as it may be
    /// somebody else's. The owner's link is followed; a FIFO is not waited on.
    pub fn read(&self) -> Res<Option<Vec<u8>>> {
        self.judge()?;
        let p = self.path.display();
        let rm = || crate::util::shell_path(&self.path);
        match fs::metadata(self.real()) {
            Ok(m) if m.is_dir() => {
                bail!(
                    "{p} is a directory, not a regular file — remove it (`rm -r {}`)",
                    rm()
                )
            }
            Ok(m) if !m.is_file() => {
                bail!(
                    "{p} is not a regular file (a FIFO or device?) — remove it (`rm {}`)",
                    rm()
                )
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(self.unread(e)),
        }
        let f = crate::util::open_nofollow(&self.target()?).map_err(|e| self.unread(e))?;
        self.bytes(f).map(Some)
    }

    fn unread(&self, e: std::io::Error) -> String {
        format!(
            "cannot read {}: {e} — 5w leaves it as it is; make it readable, or remove it",
            self.path.display()
        )
    }

    /// What the open hook `f` holds.
    fn bytes(&self, f: fs::File) -> Res<Vec<u8>> {
        use std::io::Read;
        let p = self.path.display();
        let cannot = |e| self.unread(e);
        if !f.metadata().map_err(cannot)?.is_file() {
            bail!(
                "{p} is not a regular file — remove it (`rm {}`)",
                crate::util::shell_path(&self.path)
            );
        }
        let cap = crate::util::FILE_CAP;
        let mut b = Vec::new();
        f.take(cap + 1).read_to_end(&mut b).map_err(cannot)?;
        if b.len() as u64 > cap {
            bail!(
                "{p} is larger than the {} MB 5w reads of it, so is not one it wrote — call 5w from it, or move it aside",
                cap >> 20
            );
        }
        Ok(b)
    }

    /// The folder the hook's file is in, open, and its name there: what is done
    /// by that handle stays in it, whatever is put in its place since. In a
    /// checkout no symlink is followed on the way. None: not there, nor made.
    fn folder(&self, make: bool) -> Res<Option<(Dir, OsString)>> {
        let cannot = |e: std::io::Error| format!("cannot open {}: {e}", self.path.display());
        let Some((root, rel)) = &self.root else {
            if make && let Some(d) = self.path.parent() {
                fs::create_dir_all(d).map_err(cannot)?;
            }
            let t = self.target()?;
            let (Some(d), Some(name)) = (t.parent(), t.file_name()) else {
                bail!("{} names no file", self.path.display());
            };
            return Ok(Some((Dir::at(d).map_err(cannot)?, name.to_owned())));
        };
        let name = rel.file_name().unwrap_or_default().to_owned();
        match Dir::open(root)
            .and_then(|d| d.above(rel, make))
            .map_err(cannot)?
        {
            Above::Open(d) => Ok(Some((d, name))),
            Above::Missing => Ok(None),
            Above::Blocked(at) => bail!(
                "{} cannot be used: {} is a symlink or no directory",
                self.path.display(),
                root.join(at).display()
            ),
        }
    }

    /// Remove the hook: in the owner's place a link there, not what it leads to.
    pub fn remove(&self) -> Res<()> {
        self.judge()?;
        let done = match self.owners() {
            true => fs::remove_file(&self.path),
            false => match self.folder(false)? {
                Some((dir, name)) => dir.unlink(&name),
                None => Ok(()),
            },
        };
        done.map_err(|e| format!("cannot remove {}: {e}", self.path.display()))
    }

    /// Whether these bytes are a hook 5w wrote: whatever else is in them.
    pub fn ours(text: &[u8]) -> bool {
        text.windows(HOOK_MARK.len())
            .any(|w| w == HOOK_MARK.as_bytes())
    }

    /// The file the hook is: `real`, and in the owner's place what a link
    /// there leads to, one that does not exist yet included.
    fn target(&self) -> Res<PathBuf> {
        let mut at = self.real();
        if self.root.is_some() {
            return Ok(at);
        }
        for _ in 0..40 {
            let Ok(to) = fs::read_link(&at) else {
                return Ok(at);
            };
            at = at.parent().unwrap_or(Path::new("/")).join(to);
        }
        bail!("{} is a loop of symlinks", self.path.display())
    }

    /// What `write` needs: the hook itself, so one made read-only is refused,
    /// and the folder its new file is made in and renamed within.
    pub fn write_parts(&self) -> Vec<crate::writable::Part> {
        use crate::writable::Part;
        let mut parts = vec![Part::Path(self.path.clone())];
        if let Ok(t) = self.target()
            && let Some(d) = t.parent()
        {
            parts.push(Part::Path(d.to_path_buf()));
        }
        parts
    }

    /// `mode` with execute wherever it gives read, and for the owner: git asks
    /// whether the user running it may execute the hook, not whether anyone
    /// may, and on a server that is whoever pushes.
    fn with_execute(mode: u32) -> u32 {
        mode | ((mode & 0o444) >> 2) | 0o100
    }

    /// Whether everyone who can read the hook, and its owner, can run it: git
    /// skips a hook the user running it cannot.
    pub fn is_executable(&self) -> bool {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(self.real()).is_ok_and(|m| {
            let mode = m.permissions().mode();
            Self::with_execute(mode) == mode
        })
    }

    /// Make the hook executable, by the handle it was opened with: in a
    /// checkout never through a link, one put there since it was judged
    /// included.
    pub fn make_executable(&self) -> Res<()> {
        use std::os::unix::fs::PermissionsExt;
        self.judge()?;
        let f = match self.folder(false)? {
            Some((dir, name)) => dir.file(&name),
            None => Err(std::io::ErrorKind::NotFound.into()),
        };
        f.and_then(|f| {
            let m = f.metadata()?;
            if !m.is_file() {
                return Err(std::io::Error::other("not a regular file"));
            }
            f.set_permissions(fs::Permissions::from_mode(Self::with_execute(
                m.permissions().mode() & 0o7777,
            )))
        })
        .map_err(|e| {
            let p = self.path.display().to_string();
            let mode = fs::metadata(self.real())
                .map_or(0o755, |m| Self::with_execute(m.permissions().mode() & 0o7777));
            let fix = format!("chmod {mode:o} {}", crate::util::shell_path(&self.path));
            format!(
                "cannot make {p} executable, and git ignores it for whoever cannot run it: {e}; its owner runs `{fix}` where it can be changed"
            )
        })
    }

    /// Write `script` as the hook, executable: a new file beside it, renamed
    /// over it, so a write cut short (a full disk) leaves what was there, not
    /// an empty hook. In a checkout judged first; the owner's link stays, and
    /// what it points at is replaced. What is there is looked at again just
    /// before: a hook that is not 5w's, one that appeared meanwhile included,
    /// is not replaced.
    pub fn write(&self, script: &str) -> Res<()> {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        self.judge()?;
        let Some((dir, name)) = self.folder(true)? else {
            bail!("cannot write {}: its folder is gone", self.path.display());
        };
        let new = format!(".{}.5w-{}", name.to_string_lossy(), std::process::id());
        let new = OsString::from(new);
        // One left by a killed run of the same pid; `create` follows no link.
        let _ = dir.unlink(&new);
        let cannot = |e: std::io::Error| format!("cannot write {}: {e}", self.path.display());
        let done = (|| {
            dir.create(&new, 0o755)
                .and_then(|mut f| {
                    f.write_all(script.as_bytes())?;
                    f.set_permissions(fs::Permissions::from_mode(0o755))?;
                    f.sync_all()
                })
                .map_err(cannot)?;
            // Looked at again, by the same handle.
            let there = match dir.file(&name) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                f => Some(self.bytes(f.map_err(|e| self.unread(e))?)?),
            };
            match there {
                // A link, unlike a rename, fails where something is; some
                // filesystems have none.
                None => match dir.hard_link(&new, &name) {
                    Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => {
                        dir.rename(&new, &name)
                    }
                    r => r,
                }
                .map_err(cannot),
                Some(t) if Self::ours(&t) => dir.rename(&new, &name).map_err(cannot),
                Some(_) => bail!(
                    "{} exists and is not ours; call 5w from it instead (see `5w hook` in the README)",
                    self.path.display()
                ),
            }
        })();
        // Gone already where it was renamed.
        let _ = dir.unlink(&new);
        done
    }
}

/// Notes for `doctor`: what is older than this binary, or missing a pin.
pub fn notes(repo: &Repo) -> Res<Vec<String>> {
    let mut out = Vec::new();
    match &repo.cfg.requires {
        None => out.push(format!(
            "no `requires` in .5w.toml — `5w update-files --pin` pins {VERSION}, so an older 5w refuses clearly"
        )),
        Some(r) if parse_version(r) < parse_version(VERSION) => out.push(format!(
            "requires = \"{r}\"; this is {VERSION} — raise the pin once the project relies on {VERSION} (`5w update-files --pin`)"
        )),
        _ => {}
    }
    if let Some(p) = repo.committed_file("PROTOCOL.md")?
        && p != protocol_text()
    {
        // The advice has to be the command that works: `update-files` refuses
        // to replace a copy it cannot date, so name `--force` where it would.
        out.push(match stamp(&p, "protocol").as_deref() {
            Some(v) if parse_version(v) < parse_version(VERSION) => {
                format!("PROTOCOL.md is from {v}; this is {VERSION} — `5w update-files`")
            }
            Some(v) if v == VERSION => "PROTOCOL.md was edited by hand, or written by another build of this version; `5w update-files --force` restores 5w's text".into(),
            Some(v) => format!(
                "PROTOCOL.md is from {v} and this is {VERSION}, so it is the newer copy — `5w update-files --force` replaces it anyway"
            ),
            None => format!(
                "PROTOCOL.md carries no 5w stamp; this is {VERSION} — `5w update-files --force` restores 5w's text"
            ),
        });
    }
    let mut hooks = Vec::new();
    for kind in HOOK_KINDS {
        match HookAt::new(repo, kind) {
            Ok(h) => hooks.push((kind, h)),
            // A note, so that doctor's others are still told; once, for both.
            Err(e) if !out.contains(&e) => out.push(e),
            Err(_) => {}
        }
    }
    // Only the hooks that run here: pre-commit where commits are made (a
    // checkout, or a bare repository's worktrees), pre-receive in a bare one.
    let commits = !repo.bare || git::has_linked_worktree(&repo.primary)?;
    let here = |kind: &str| match kind {
        "pre-receive" => repo.bare,
        _ => commits,
    };
    for (kind, hook) in &hooks {
        let t = match hook.read() {
            Ok(Some(t)) if HookAt::ours(&t) => t,
            // What `judge` refuses, a link in a checkout, is `skipped`'s to say.
            Err(e) if hook.judge().is_ok() => {
                out.push(e);
                continue;
            }
            _ => continue,
        };
        if t != hook_script(repo, kind).as_bytes() {
            out.push(format!(
                "the {kind} hook is from an older 5w — `5w update-files` refreshes it"
            ));
        }
        if !hook.is_executable() {
            out.push(format!(
                "the {kind} hook {} is not executable for everyone who can read it, and git skips it for whoever cannot run it — `5w hook install {kind}`",
                hook.path.display()
            ));
        }
    }
    for (kind, hook) in &hooks {
        if here(kind)
            && let Some(n) = hook.skipped(kind)
        {
            out.push(n);
        }
    }
    Ok(out)
}

/// The line `init` ends with where 5w's hook is not installed: the command that installs
/// it, or why that would not work here. `init` leaves hooks alone: they are local, and
/// run at every commit, so whoever works in the clone chooses them.
pub fn hook_missing(repo: &Repo) -> Option<String> {
    let bare = repo.bare && !git::has_linked_worktree(&repo.primary).unwrap_or(false);
    let kind = HOOK_KINDS[bare as usize];
    let not = |why: String| Some(format!("the {kind} hook is not installed: {why}"));
    let hook = match HookAt::new(repo, kind) {
        Ok(h) => h,
        Err(e) => return not(e),
    };
    match hook.judge().and_then(|()| hook.read()) {
        Err(e) => return not(e),
        Ok(Some(t)) if HookAt::ours(&t) => return None,
        Ok(Some(_)) => {
            return not(format!(
                "{} exists and is not ours; call 5w from it instead (see `5w hook` in the README)",
                hook.path.display()
            ));
        }
        Ok(None) => {}
    }
    let mut args = vec!["hook".into(), "install".into()];
    if bare {
        args.push(kind.into());
    }
    let cmd = crate::writable::command_line(&repo.cfg.cmd_tasks, &args);
    match crate::writable::unwritable(repo, &hook.write_parts()) {
        Some(why) => not(why.refusal(&cmd)),
        None => Some(format!(
            "the {kind} hook, which checks queue edits, is not installed — `{cmd}`"
        )),
    }
}

/// The hooks 5w installs.
const HOOK_KINDS: [&str; 2] = ["pre-commit", "pre-receive"];

/// Both hooks 5w installs, with where each is.
fn hooks_of(repo: &Repo) -> Res<Vec<(&'static str, HookAt)>> {
    HOOK_KINDS
        .into_iter()
        .map(|k| Ok((k, HookAt::new(repo, k)?)))
        .collect()
}

/// The hooks 5w installed that differ from this version's, or that git would
/// skip as not executable: what `update-files` mends, with where each is and
/// whether its text is to be written anew.
fn stale_hooks(repo: &Repo) -> Res<Vec<(&'static str, HookAt, bool)>> {
    let mut out = Vec::new();
    for (kind, hook) in hooks_of(repo)? {
        let Some(t) = hook.read().ok().flatten().filter(|t| HookAt::ours(t)) else {
            continue;
        };
        let outdated = t != hook_script(repo, kind).as_bytes();
        if outdated || !hook.is_executable() {
            out.push((kind, hook, outdated));
        }
    }
    Ok(out)
}

/// A hook in a `core.hooksPath` outside the repository, which cannot be
/// written here: no checkout or git directory holds it, so no other place
/// to run `update-files` writes it either (a directory shared read-only).
fn shared_read_only(repo: &Repo, hook: &HookAt) -> bool {
    let common = repo.common.canonicalize().unwrap_or(repo.common.clone());
    let at = hook.path.canonicalize().unwrap_or(hook.path.clone());
    hook.root.is_none()
        && !at.starts_with(&common)
        && crate::writable::unwritable(repo, &hook.write_parts()).is_some()
}

/// `5w update-files [--pin] [--force]`: rewrite what 5w installed, in the
/// worktree you stand in, and leave it for you to review and commit. A
/// PROTOCOL.md it cannot prove is older than its own stops the whole run
/// (`undatable`), so a refusal writes nothing at all — not the pin either.
pub fn update_files(repo: &Repo, args: &[String]) -> Res<()> {
    let pin = args.iter().any(|a| a == "--pin");
    let force = args.iter().any(|a| a == "--force");
    if let Some(a) = args.iter().find(|a| *a != "--pin" && *a != "--force") {
        if a.starts_with('-') {
            return Err(crate::tasks::unknown_flag(repo, "update-files", a));
        }
        bail!(
            "update-files takes only --pin and --force, not {a:?} ({} update-files --help)",
            repo.cfg.cmd_tasks
        );
    }
    let top =
        git::toplevel(&repo.cwd).ok_or("update-files writes into a worktree; run it inside one")?;
    let top = Path::new(&top);
    let mut changed = Vec::new();

    // Judged before anything is written: a run that refuses leaves the worktree
    // exactly as it was.
    let proto = top.join("PROTOCOL.md");
    crate::util::refuse_link(&proto)?;
    if pin {
        crate::util::refuse_link(&top.join(crate::store::CONFIG_FILE))?;
    }
    let have = crate::util::read_in(
        top,
        "PROTOCOL.md",
        crate::util::SMALL_CAP,
        Some(&repo.trunk),
    )?;
    let want = protocol_text();
    let stale = have.as_deref() != Some(want.as_str());
    if let Some(t) = have.filter(|_| stale && !force)
        && let Some(why) = undatable(&t, &want)
    {
        bail!("{why}");
    }
    // A stale hook is rewritten last: asked about before the first write. One
    // in a shared read-only directory is left with a note: hooks are local and
    // never committed, and the files this run refreshes are not held up by it.
    // Only a new text is a write: a mode alone is tried below.
    let (rewrite, chmod): (Vec<_>, Vec<_>) = stale_hooks(repo)?
        .into_iter()
        .partition(|(_, _, outdated)| *outdated);
    let (shared, rewrite): (Vec<_>, Vec<_>) = rewrite
        .into_iter()
        .partition(|(_, h, _)| shared_read_only(repo, h));
    let mut notes: Vec<String> = shared
        .iter()
        .map(|(kind, h, _)| {
            format!(
                "the {kind} hook {} is from an older 5w and cannot be written here: left as it is; whoever can write it runs `{}`",
                h.path.display(),
                crate::writable::command_line(
                    &repo.cfg.cmd_tasks,
                    &["hook".into(), "install".into(), kind.to_string()]
                )
            )
        })
        .collect();
    let parts: Vec<_> = rewrite
        .iter()
        .flat_map(|(_, h, _)| h.write_parts())
        .collect();
    // It writes into this worktree: the rerun goes there first.
    let rerun = format!(
        "cd {} && {}",
        crate::util::shell_path(top),
        crate::writable::command_line(&format!("{} update-files", repo.cfg.cmd_tasks), args)
    );
    crate::writable::require(repo, &parts, &rerun)?;
    // A hook that is another's to change holds up nothing else.
    for (kind, hook, _) in chmod {
        match hook.make_executable() {
            Ok(()) => changed.push(format!("{kind} hook")),
            Err(e) => notes.push(e),
        }
    }
    if stale {
        crate::util::write_file(&proto, &want)?;
        changed.push("PROTOCOL.md".to_string());
    }

    if pin {
        let cfg = top.join(crate::store::CONFIG_FILE);
        let text = crate::util::read_in(
            top,
            crate::store::CONFIG_FILE,
            crate::util::SMALL_CAP,
            Some(&repo.trunk),
        )?
        .ok_or_else(|| format!("no {} in this worktree", crate::store::CONFIG_FILE))?;
        let line = format!("requires = \"{VERSION}\"");
        // The pin is the last `requires`; the one rewritten, the others dropped.
        let at = crate::config::requires_lines(&text);
        let last = at.last().map(|(n, _)| *n);
        let mut lines: Vec<String> = text
            .lines()
            .enumerate()
            .filter_map(|(i, l)| match at.iter().any(|(n, _)| *n == i + 1) {
                false => Some(l.to_string()),
                true if last == Some(i + 1) => Some(line.clone()),
                true => None,
            })
            .collect();
        if last.is_none() {
            // Before the first key, after any leading comments.
            let at = lines
                .iter()
                .position(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
                .unwrap_or(lines.len());
            lines.insert(at, line.clone());
            lines.insert(
                at,
                "# The oldest 5w this project works with; an older one refuses.".into(),
            );
        }
        let new = lines.join("\n") + "\n";
        if new != text {
            crate::util::write_file(&cfg, new)?;
            changed.push(format!("{} ({line})", crate::store::CONFIG_FILE));
        }
    }

    // Local like the hooks, and needed for the same reason: without it this
    // clone reads every submitted task as open (`review`).
    for r in crate::review::fetch_reviews(repo) {
        changed.push(format!(
            "remote.{r}.fetch ({})",
            crate::review::FETCH_REFSPEC
        ));
    }
    // One the config did not take (read-only, or locked) is said, as `doctor` would.
    for r in crate::review::unfetched_remotes(repo) {
        notes.push(crate::writable::config_not_recorded(
            &repo.common,
            &format!("remote.{r}.fetch"),
            &rerun,
        ));
    }
    // One in a checkout behind a symlink is not read, so not known as ours
    // (`stale_hooks`): left as it is.
    // One refused this late still leaves the rest done, and said below.
    let mut refused = Ok(());
    for (kind, hook, _) in rewrite {
        match hook.write(&hook_script(repo, kind)) {
            Ok(()) => changed.push(format!("{kind} hook")),
            Err(e) if refused.is_ok() => refused = Err(e),
            Err(e) => notes.push(e),
        }
    }

    if changed.is_empty() && notes.is_empty() && refused.is_ok() {
        println!("  up to date with 5w {VERSION}");
    } else if !changed.is_empty() {
        for c in &changed {
            println!("  updated {c}");
        }
        println!(
            "  review and commit the tracked files like any change (hooks are local and need no commit)"
        );
    }
    for n in &notes {
        println!("  {n}");
    }
    refused
}

// --- version --latest and self-update ----------------------------------------------------
//
// Releases are read from `<repository>/releases` (FIVEW_RELEASES_URL overrides it,
// for a mirror): `latest/download/SHA256SUMS` names the newest version in its
// asset names, and `download/v<version>/` holds the binaries, SHA256SUMS and
// SHA256SUMS.asc. curl fetches, gpg checks the signature against the key built
// into this binary, and the hash is computed here. FIVEW_RELEASE_KEY names
// another armored key, honoured only for a file:// FIVEW_RELEASES_URL (tests,
// a local mirror): a key from the environment must not redirect trust for a
// network download.

fn releases_url() -> String {
    std::env::var("FIVEW_RELEASES_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_string())
        .unwrap_or_else(|| RELEASES.to_string())
}

/// How an asset's name ends, after the architecture: the systems a release is for.
const LINUX: &str = "-unknown-linux-musl";
const MACOS: &str = "-apple-darwin";

fn asset_name(version: &str) -> String {
    let system = match cfg!(target_os = "macos") {
        true => MACOS,
        false => LINUX,
    };
    format!("5w-{version}-{}{system}", std::env::consts::ARCH)
}

/// Fail with one line if a tool is not on PATH.
fn need(tool: &str, what: &str) -> Res<()> {
    match std::process::Command::new(tool)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
    {
        Ok(_) => Ok(()),
        Err(_) => {
            bail!("{what} needs {tool} on PATH; install {tool}, or get 5w by hand: {RELEASES}")
        }
    }
}

/// Download `url` to `to`, at most `max` bytes; `Ok(false)` when the server has
/// no such file.
fn fetch(url: &str, to: &Path, max: u64) -> Res<bool> {
    let o = std::process::Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https,file",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "20",
            "--max-time",
            "300",
            "--max-filesize",
        ])
        .arg(max.to_string())
        .arg("-o")
        .arg(to)
        // As --url's value, a URL starting with `-` cannot be read as an option.
        .arg("--url")
        .arg(url)
        .output()
        .map_err(|e| format!("curl: {e}"))?;
    if o.status.success() {
        return Ok(true);
    }
    match o.status.code() {
        // 22: an HTTP error (404); 37: a file:// path that does not exist.
        Some(22) | Some(37) => return Ok(false),
        Some(63) => bail!("{url} is over {max} bytes; not a 5w release file"),
        _ => {}
    }
    let err = String::from_utf8_lossy(&o.stderr);
    bail!(
        "cannot download {url}: {}",
        err.lines().next().unwrap_or("curl failed").trim()
    )
}

/// A private scratch directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Res<Scratch> {
        use std::os::unix::fs::DirBuilderExt;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let p = std::env::temp_dir().join(format!("5w-update-{}-{nanos}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&p)
            .map_err(|e| format!("cannot create {}: {e}", p.display()))?;
        Ok(Scratch(p))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let gnupg = self.0.join("gnupg");
        if gnupg.exists() {
            let _ = std::process::Command::new("gpgconf")
                .args(["--kill", "all"])
                .env("GNUPGHOME", &gnupg)
                .output();
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// SHA256SUMS exactly as ci/release.sh writes it: one or more lines of
/// `<64 lowercase hex>  5w-<x.y.z>-<arch>-unknown-linux-musl`, or
/// `-apple-darwin` for macOS, each ending in a newline, one version throughout,
/// no name twice. Anything else — a blank line, another kind of line, a path —
/// refuses the whole file, so a signed text that merely contains such a line (a
/// commit, say) is not a release.
/// Returns the version and the (name, hash) pairs.
fn parse_sums(text: &str) -> Option<(String, Vec<(String, String)>)> {
    let body = text.strip_suffix('\n')?;
    let mut version: Option<String> = None;
    let mut out: Vec<(String, String)> = Vec::new();
    for line in body.split('\n') {
        let (hash, name) = line.split_once("  ")?;
        if hash.len() != 64 || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let rest = name.strip_prefix("5w-")?;
        let (v, target) = rest.split_once('-')?;
        let canonical =
            v.bytes().all(|b| b.is_ascii_digit() || b == b'.') && parse_version(v).is_some();
        let arch = [LINUX, MACOS]
            .into_iter()
            .find_map(|s| target.strip_suffix(s))?;
        let arch_ok = !arch.is_empty()
            && arch
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !canonical || !arch_ok || version.as_deref().is_some_and(|x| x != v) {
            return None;
        }
        if out.iter().any(|(n, _)| n == name) {
            return None;
        }
        version = Some(v.to_string());
        out.push((name.to_string(), hash.to_string()));
    }
    Some((version?, out))
}

/// The newest release's version, from the asset names in its SHA256SUMS.
fn latest(tmp: &Path) -> Res<String> {
    let url = format!("{}/latest/download/SHA256SUMS", releases_url());
    let to = tmp.join("latest-SHA256SUMS");
    if !fetch(&url, &to, SMALL)? {
        bail!("no release found at {url}");
    }
    let text = fs::read_to_string(&to).unwrap_or_default();
    parse_sums(&text)
        .map(|(v, _)| v)
        .ok_or_else(|| format!("{url} is not a 5w SHA256SUMS; refusing it"))
}

pub fn own_version_line() -> String {
    match option_env!("FIVEW_COMMIT") {
        Some(c) => format!("5w {VERSION} ({c})"),
        None => format!("5w {VERSION}"),
    }
}

/// `5w version [--latest]`: this binary's version; with `--latest`, the newest
/// release too. Changes nothing.
pub fn version(args: &[String]) -> Res<()> {
    let mut want_latest = false;
    for a in args {
        match a.as_str() {
            "--latest" => want_latest = true,
            f if f.starts_with('-') => bail!("unknown flag {f} for version (5w version --help)"),
            a => bail!("unexpected {a:?} (5w version --help)"),
        }
    }
    if !want_latest {
        println!("{}", own_version_line());
        return Ok(());
    }
    need("curl", "version --latest")?;
    let tmp = Scratch::new()?;
    let newest = latest(&tmp.0)?;
    let (have, new) = (parse_version(VERSION), parse_version(&newest));
    if new > have {
        println!("5w {VERSION}; newest release {newest} → 5w self-update --latest");
    } else if new == have {
        println!("5w {VERSION} is the newest release");
    } else {
        println!("5w {VERSION}; newest release {newest} is older");
    }
    Ok(())
}

/// `requires` from the `.5w.toml` of the worktree you stand in, read without
/// loading the config — which refuses when the pin is newer than this binary,
/// the very case self-update is for.
fn pinned() -> Option<String> {
    let cwd = std::env::current_dir().ok()?;
    let top = git::toplevel(&cwd)?;
    let text = crate::util::read_in(
        Path::new(&top),
        crate::store::CONFIG_FILE,
        crate::util::SMALL_CAP,
        None,
    )
    .ok()
    .flatten()?;
    // The last, as the config reads a key given twice.
    crate::config::requires_lines(&text).pop().map(|(_, v)| v)
}

/// `5w self-update [--latest]`: install the version the project pins, or the
/// newest, after checking SHA256SUMS is signed by the release key and the
/// binary matches it. Nothing is written unless both hold.
pub fn self_update(args: &[String]) -> Res<()> {
    let mut want_latest = false;
    for a in args {
        match a.as_str() {
            "--latest" => want_latest = true,
            f if f.starts_with('-') => {
                bail!("unknown flag {f} for self-update (5w self-update --help)")
            }
            a => bail!("unexpected {a:?} (5w self-update --help)"),
        }
    }
    if !cfg!(any(target_os = "linux", target_os = "macos")) {
        bail!("self-update installs Linux and macOS binaries; get 5w by hand: {RELEASES}");
    }
    need("curl", "self-update")?;
    need("gpg", "self-update")?;
    let trust = release_key()?;
    let tmp = Scratch::new()?;
    let have = parse_version(VERSION);
    let target = if want_latest {
        let v = latest(&tmp.0)?;
        if parse_version(&v) <= have {
            println!("5w {VERSION} is the newest release; nothing to do");
            return Ok(());
        }
        v
    } else {
        let Some(v) = pinned() else {
            bail!(
                "no `requires` in {} here to install; run in a project that pins one, or 5w self-update --latest",
                crate::store::CONFIG_FILE
            )
        };
        if parse_version(&v).is_none() {
            bail!(
                "requires = {v:?} is not a version like \"0.1.3\"; fix {}",
                crate::store::CONFIG_FILE
            );
        }
        if parse_version(&v) <= have {
            println!(
                "5w {VERSION} satisfies requires = \"{v}\"; nothing to do (5w self-update --latest for the newest)"
            );
            return Ok(());
        }
        v
    };

    // macOS names a symlink it was run through: the binary is replaced, not the link.
    let exe = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|e| format!("cannot find this binary: {e}"))?;
    let base = format!("{}/download/v{target}", releases_url());
    let asset = asset_name(&target);
    let sums = tmp.0.join("SHA256SUMS");
    let sig = tmp.0.join("SHA256SUMS.asc");
    let bin = tmp.0.join(&asset);
    if !fetch(&format!("{base}/SHA256SUMS"), &sums, SMALL)? {
        bail!("no release v{target} at {base}");
    }
    if !fetch(&format!("{base}/SHA256SUMS.asc"), &sig, SMALL)? {
        bail!("release v{target} has no SHA256SUMS.asc (not signed yet); nothing installed");
    }
    if !fetch(&format!("{base}/{asset}"), &bin, BINARY)? {
        bail!(
            "release v{target} has no {asset}; nothing installed — get or build 5w by hand: {RELEASES}"
        );
    }

    verify_signature(&tmp.0, &trust, &sums, &sig)
        .map_err(|e| format!("v{target}: {e}; nothing installed"))?;
    let text = fs::read_to_string(&sums).unwrap_or_default();
    let Some((listed_version, listed)) = parse_sums(&text) else {
        bail!("SHA256SUMS for v{target} is not in the release format; nothing installed");
    };
    if listed_version != target {
        bail!("SHA256SUMS for v{target} names {listed_version}; nothing installed");
    }
    let Some((_, listed)) = listed.into_iter().find(|(n, _)| *n == asset) else {
        bail!("SHA256SUMS for v{target} does not list {asset}; nothing installed");
    };
    let bytes = fs::read(&bin).map_err(|e| e.to_string())?;
    if hex(&sha256(&bytes)) != listed {
        bail!("{asset} does not match SHA256SUMS; nothing installed");
    }

    // Beside the target, so the rename is atomic; synced before and after.
    let dir = exe.parent().ok_or("this binary has no directory")?;
    let staged = dir.join(format!(".5w-update-{}", std::process::id()));
    // A file of this name is this process id's own leftover (a crashed update
    // under a reused pid): never a binary in use, so it goes.
    let _ = fs::remove_file(&staged);
    let stage = || -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&staged)?;
        f.write_all(&bytes)?;
        f.sync_all()
    };
    let rights = |e: &std::io::Error| {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            format!("; rerun as a user who can write {}", dir.display())
        } else {
            String::new()
        }
    };
    if let Err(e) = stage() {
        let _ = fs::remove_file(&staged);
        bail!("cannot write {}: {e}{}", staged.display(), rights(&e));
    }
    if let Err(e) = fs::rename(&staged, &exe) {
        let _ = fs::remove_file(&staged);
        bail!("cannot replace {}: {e}{}", exe.display(), rights(&e));
    }
    println!("5w {VERSION} → {target} ({})", exe.display());
    if let Err(e) = fs::File::open(dir).and_then(|d| d.sync_all()) {
        eprintln!(
            "warning: installed, but syncing {} failed ({e}); a crash now could undo the update",
            dir.display()
        );
    }
    Ok(())
}

/// The armored key to trust and the fingerprint a signature must carry: the
/// embedded release key and its signing subkey, or FIVEW_RELEASE_KEY — only
/// with a file:// FIVEW_RELEASES_URL — and then its primary key.
fn release_key() -> Res<(String, Option<&'static str>)> {
    let Some(p) = std::env::var_os("FIVEW_RELEASE_KEY") else {
        return Ok((SIGNING_KEY.to_string(), Some(SIGNING_FPR)));
    };
    if !releases_url().starts_with("file://") {
        bail!(
            "FIVEW_RELEASE_KEY is honoured only with a file:// FIVEW_RELEASES_URL; unset it to trust the release key"
        );
    }
    let key = fs::read_to_string(&p)
        .map_err(|e| format!("FIVEW_RELEASE_KEY {}: {e}", Path::new(&p).display()))?;
    Ok((key, None))
}

/// Check `sig` is exactly one good, unexpired, unrevoked signature over `sums`
/// by the trusted key, in a keyring holding that key alone.
fn verify_signature(
    tmp: &Path,
    (key, fpr): &(String, Option<&str>),
    sums: &Path,
    sig: &Path,
) -> Res<()> {
    use std::os::unix::fs::DirBuilderExt;
    let home = tmp.join("gnupg");
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&home)
        .map_err(|e| e.to_string())?;
    let key_file = tmp.join("key.asc");
    fs::write(&key_file, key).map_err(|e| e.to_string())?;
    let gpg = |args: &[&std::ffi::OsStr]| {
        std::process::Command::new("gpg")
            .env("GNUPGHOME", &home)
            .args(["--batch", "--no-tty", "--status-fd", "1"])
            .args(args)
            .output()
            .map_err(|e| format!("gpg: {e}"))
    };
    let imported = gpg(&["--import".as_ref(), key_file.as_os_str()])?;
    if !imported.status.success() {
        bail!("cannot import the release key into gpg");
    }
    // With a key from FIVEW_RELEASE_KEY, its primary fingerprint.
    let primary = match fpr {
        Some(_) => None,
        None => {
            let o = gpg(&["--with-colons".as_ref(), "--list-keys".as_ref()])?;
            let listed = String::from_utf8_lossy(&o.stdout).into_owned();
            let mut lines = listed.lines();
            let mut found = Vec::new();
            while let Some(l) = lines.next() {
                if l.starts_with("pub:")
                    && let Some(f) = lines.next().and_then(|n| n.strip_prefix("fpr:"))
                {
                    found.push(f.trim_matches(':').to_string());
                }
            }
            if found.len() != 1 {
                bail!("FIVEW_RELEASE_KEY must hold exactly one public key");
            }
            found.pop()
        }
    };
    let o = gpg(&["--verify".as_ref(), sig.as_os_str(), sums.as_os_str()])?;
    let status = String::from_utf8_lossy(&o.stdout);
    let count = |tag: &str| {
        status
            .lines()
            .filter(|l| l.starts_with(&format!("[GNUPG:] {tag} ")))
            .count()
    };
    let validsig: Vec<Vec<&str>> = status
        .lines()
        .filter_map(|l| l.strip_prefix("[GNUPG:] VALIDSIG "))
        .map(|l| l.split(' ').collect())
        .collect();
    let by_key = validsig.len() == 1
        && match (fpr, &primary) {
            (Some(f), _) => validsig[0].first() == Some(f),
            (None, Some(p)) => validsig[0].last() == Some(&p.as_str()),
            (None, None) => false,
        };
    let bad = ["EXPSIG", "EXPKEYSIG", "REVKEYSIG", "BADSIG", "ERRSIG"]
        .iter()
        .any(|t| count(t) > 0);
    let good =
        o.status.success() && by_key && !bad && count("NEWSIG") <= 1 && count("GOODSIG") == 1;
    if !good {
        bail!("SHA256SUMS is not signed by the 5W release key");
    }
    Ok(())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SHA-256 (FIPS 180-4), so checking a download needs no sha256sum.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64).wrapping_mul(8)).to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, c) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
        }
        for i in 16..64 {
            w[i] = w[i - 16]
                .wrapping_add(
                    w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3),
                )
                .wrapping_add(w[i - 7])
                .wrapping_add(
                    w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10),
                );
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let t1 = hh
                .wrapping_add(e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25))
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let t2 = (a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22))
                .wrapping_add((a & b) ^ (a & c) ^ (b & c));
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 32];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}
