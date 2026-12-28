//! What every test here is built from: a scratch repository driven through
//! the binary, and the helpers that set one up.

pub use std::path::{Path, PathBuf};

pub use crate::spawn::{Cmd, Command};

pub use std::process::Output;

pub use std::sync::atomic::{AtomicU32, Ordering};

pub static N: AtomicU32 = AtomicU32::new(0);

/// The binary under test: the one cargo built, or a release artifact named by
/// FIVEW_TEST_BIN (a file called `5w`), so a release is tested as shipped.
pub fn bin5w() -> String {
    std::env::var("FIVEW_TEST_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_5w").to_string())
}

pub struct Repo {
    pub root: PathBuf,
    pub main: PathBuf,
}

/// A home directory under the test's root, beside `GIT_CONFIG_GLOBAL` and
/// `GIT_CONFIG_NOSYSTEM`: with HOME and XDG_CONFIG_HOME pointing at scratch
/// directories, nothing of the real user's `~/.gitconfig`, `~/.config/git` or
/// `~/.config/5w` reaches a test, whichever variable a git call honours.
fn scratch_home(c: &mut Cmd, root: &Path) {
    let home = root.join("home");
    let _ = std::fs::create_dir_all(&home);
    c.env("HOME", &home)
        .env("XDG_CONFIG_HOME", root.join("config"));
}

pub fn env(c: &mut Cmd, root: &Path) {
    scratch_home(c, root);
    c.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("NO_COLOR", "1")
        .env("FIVEW_WT_ROOT", root.join("wt"))
        // The owner's repository allowlist is looked for here, where there is
        // none: a test that wants one writes it (`allowlist`).
        .env("XDG_CONFIG_HOME", root.join("config"))
        // Hooks call `5w` from PATH: make that the binary under test.
        .env("PATH", path_with_5w());
}

pub fn env_with_relative_wt_root(c: &mut Cmd, root: &Path) {
    scratch_home(c, root);
    c.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("NO_COLOR", "1")
        // Don't set FIVEW_WT_ROOT to test relative path normalization
        .env("XDG_CONFIG_HOME", root.join("config"))
        // Hooks call `5w` from PATH: make that the binary under test.
        .env("PATH", path_with_5w());
}

impl Repo {
    pub fn new(name: &str) -> Repo {
        let r = Repo::uninit(name, "main");
        r.ok(&r.main, &["init"]);
        r
    }

    /// A repository with one commit on `branch` and no 5W files yet.
    pub fn uninit(name: &str, branch: &str) -> Repo {
        let root = std::env::temp_dir().join(format!(
            "5w-test-{name}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        let main = root.join("repo");
        std::fs::create_dir_all(&main).unwrap();
        let r = Repo { root, main };
        r.git(&r.main, &["init", "-q", "-b", branch]);
        std::fs::write(r.main.join("README"), "hi\n").unwrap();
        r.git(&r.main, &["add", "README"]);
        r.git(&r.main, &["commit", "-qm", "init"]);
        r
    }

    pub fn cli(&self, cwd: &Path, args: &[&str]) -> Output {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(cwd);
        env(&mut c, &self.root);
        c.output().unwrap()
    }

    pub fn cli_with_relative_wt(&self, cwd: &Path, args: &[&str]) -> Output {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(cwd);
        env_with_relative_wt_root(&mut c, &self.root);
        c.output().unwrap()
    }

    pub fn ok_with_relative_wt(&self, cwd: &Path, args: &[&str]) -> String {
        let o = self.cli_with_relative_wt(cwd, args);
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(o.status.success(), "5w {args:?} failed:\n{out}");
        out
    }

    /// `cli`, killed after `secs` seconds: a run that would wait forever (on a
    /// FIFO, say) fails the test instead of hanging the suite.
    pub fn cli_within(&self, secs: u64, cwd: &Path, args: &[&str]) -> Output {
        let mut c = Command::new(bin5w());
        c.args(args)
            .current_dir(cwd)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        env(&mut c, &self.root);
        within(secs, &mut c).unwrap_or_else(|| panic!("5w {args:?} still running after {secs}s"))
    }

    pub fn ok(&self, cwd: &Path, args: &[&str]) -> String {
        let o = self.cli(cwd, args);
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(o.status.success(), "5w {args:?} failed:\n{out}");
        out
    }

    pub fn fails(&self, cwd: &Path, args: &[&str]) -> String {
        let o = self.cli(cwd, args);
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(
            !o.status.success(),
            "5w {args:?} should have failed:\n{out}"
        );
        // A refusal exits 1; 101 is a panic, which a message check alone can miss.
        assert_eq!(o.status.code(), Some(1), "5w {args:?}:\n{out}");
        out
    }

    /// A refusal: exit 1 and exactly one line on stderr, which is returned.
    pub fn refuses(&self, cwd: &Path, args: &[&str]) -> String {
        refusal(&self.cli(cwd, args), args)
    }

    /// `5w args`, whatever it exits with: its stdout, then its stderr, neither
    /// holding what a terminal acts on rather than shows — a control character
    /// but a line break or a tab, a line separator, a bidirectional control, a
    /// tag character.
    pub fn harmless(&self, cwd: &Path, args: &[&str]) -> String {
        let o = self.cli(cwd, args);
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert_ne!(o.status.code(), Some(101), "5w {args:?} panicked: {out:?}");
        let raw = |c: &char| {
            c.is_control() && !matches!(c, '\n' | '\t')
                || matches!(c, '\u{61c}' | '\u{2028}'..='\u{202e}')
                || matches!(c, '\u{2066}'..='\u{2069}' | '\u{e0000}'..='\u{e007f}')
        };
        assert_eq!(out.chars().find(raw), None, "5w {args:?}: {out:?}");
        out
    }

    /// An edit whose commit landed and whose checkout did not take it: exit 0 and
    /// exactly one line on stderr, which is returned.
    pub fn lands_behind(&self, cwd: &Path, args: &[&str]) -> String {
        let o = self.cli(cwd, args);
        let err = String::from_utf8_lossy(&o.stderr).to_string();
        assert!(o.status.success(), "5w {args:?}: {err}");
        assert!(
            err.contains(" to main, but the checkout was not updated")
                && err.ends_with('\n')
                && err.matches('\n').count() == 1,
            "5w {args:?}: {err:?}"
        );
        err
    }

    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let mut c = Command::new("git");
        c.args(args).current_dir(cwd);
        env(&mut c, &self.root);
        let o = c.output().unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim_end().to_string()
    }

    pub fn tasks(&self) -> String {
        std::fs::read_to_string(self.main.join("TASKS.md")).unwrap()
    }

    pub fn commit_in(&self, wt: &Path, file: &str, content: &str) {
        std::fs::write(wt.join(file), content).unwrap();
        self.git(wt, &["add", file]);
        self.git(wt, &["commit", "-qm", &format!("edit {file}")]);
    }

    pub fn wt(&self, branch: &str) -> PathBuf {
        PathBuf::from(self.ok(&self.main, &["wt", "path", branch]).trim())
    }

    /// Every commit 5w made must itself pass the protocol it enforces.
    pub fn lint_history(&self) {
        let root = self.git(&self.main, &["rev-list", "--max-parents=0", "main"]);
        self.ok(&self.main, &["lint", &format!("{root}..main")]);
    }

    pub fn line(&self, id: u64) -> String {
        self.tasks()
            .lines()
            .find(|l| l.contains(&format!("] #{id} ")))
            .unwrap_or("")
            .to_string()
    }
}

/// Run `c`, or after `secs` seconds kill it and everything it started, and
/// return `None`. The whole process group: 5w killed alone leaves the git it
/// waits for, which can wait on a FIFO for ever, holding every file it
/// inherited (#233: a lock that kept cargo off a machine for hours).
/// The cost: Ctrl-C reaches the tests and not a 5w that hangs just then.
pub fn within(secs: u64, c: &mut Cmd) -> Option<Output> {
    use std::os::unix::process::CommandExt;
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let mut child = c.process_group(0).spawn().unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while child.try_wait().unwrap().is_none() {
        if std::time::Instant::now() > end {
            // SAFETY: a call with two integers; the group is `child`'s own, and
            // `child` is not waited for yet, so its id is not reused.
            // The result says nothing: a group of zombies alone is an error on macOS.
            unsafe { kill(-(child.id() as i32), 9) };
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    Some(child.wait_with_output().unwrap())
}

/// Make a FIFO at `path`: opening it blocks until its other end is opened.
pub fn mkfifo(path: &Path) {
    let o = Command::new("mkfifo").arg(path).output().unwrap();
    assert!(o.status.success(), "mkfifo {}: {o:?}", path.display());
}

/// Check `o` is a refusal — exit 1 and exactly one line on stderr — and return that line.
pub fn refusal(o: &Output, args: &[&str]) -> String {
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert_eq!(o.status.code(), Some(1), "5w {args:?}: {err}");
    assert!(
        err.ends_with('\n') && err.matches('\n').count() == 1,
        "5w {args:?}: a refusal is one line: {err:?}"
    );
    err
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// SHA-1 of `data`: enough to find colliding commit ids without asking git to
/// write hundreds of thousands of objects.
pub fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let mut msg = data.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((data.len() as u64) * 8).to_be_bytes());
    for block in msg.chunks(64) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks(4).enumerate() {
            w[i] = u32::from_be_bytes(word.try_into().unwrap());
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | (!b & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let t = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(*wi);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, t);
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut out = [0u8; 20];
    for (i, x) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&x.to_be_bytes());
    }
    out
}

/// Two children of `parent` with its tree, whose shas share their first 7 hex
/// digits: a birthday search over commits that differ only in their message,
/// hashed here, so git writes just the two that collide.
pub fn commits_sharing_a_prefix(r: &Repo, parent: &str) -> (String, String) {
    use std::io::Write;
    assert_eq!(parent.len(), 40, "the search hashes SHA-1 commit ids");
    let tree = r.git(&r.main, &["rev-parse", &format!("{parent}^{{tree}}")]);
    let body = |i: u32| {
        format!(
            "tree {tree}\nparent {parent}\nauthor t <t@example.com> 0 +0000\n\
             committer t <t@example.com> 0 +0000\n\ngrind {i}\n"
        )
    };
    let write = |i: u32| {
        let mut c = Command::new("git");
        c.args(["hash-object", "-t", "commit", "-w", "--stdin"])
            .current_dir(&r.main)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        env(&mut c, &r.root);
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(body(i).as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap().trim().to_string()
    };
    let mut seen = std::collections::HashMap::new();
    // Expected near 2^14.5 tries; the odds of none among 2^21 are nil.
    for i in 0..1u32 << 21 {
        let content = body(i);
        let mut object = format!("commit {}\0", content.len()).into_bytes();
        object.extend_from_slice(content.as_bytes());
        let id = sha1(&object);
        // The first 7 hex digits: 28 bits.
        let key = u32::from_be_bytes(id[..4].try_into().unwrap()) >> 4;
        if let Some(j) = seen.insert(key, i) {
            let (a, b) = (write(j), write(i));
            assert_eq!(a[..7], b[..7], "hashed ids differ from git's: {a} {b}");
            assert_ne!(a, b);
            return (a, b);
        }
    }
    panic!("no two of 2^21 commits share 7 hex digits");
}

impl Repo {
    /// A command with `input` on stdin: (succeeded, stdout and stderr).
    pub fn with_stdin(&self, args: &[&str], input: &str) -> (bool, String) {
        use std::io::Write;
        let mut c = Command::new(bin5w());
        c.args(args)
            .current_dir(&self.main)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        env(&mut c, &self.root);
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        (
            o.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    }

    /// `5w batch` with `input` on stdin: (succeeded, stdout and stderr).
    pub fn batch(&self, input: &str) -> (bool, String) {
        use std::io::Write;
        let mut c = Command::new(bin5w());
        c.arg("batch")
            .current_dir(&self.main)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        env(&mut c, &self.root);
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let o = child.wait_with_output().unwrap();
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        (o.status.success(), out)
    }
}

/// An accepted parent whose branch was deleted without shipping: the child,
/// rebased onto main without it, must not pass as "on the parent, which landed"
/// — whatever the parent's file is called.
pub fn a_parent_that_never_landed_does_not_authorise_its_child(name: &str) {
    let r = Repo::new("unlanded");
    r.ok(&r.main, &["add", "bottom"]);
    r.ok(&r.main, &["add", "top"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    std::fs::write(a.join(name), "a\n").unwrap();
    r.git(&a, &["add", "-A"]);
    r.git(&a, &["commit", "-qm", "parent"]);
    r.ok(&a, &["submit", "1"]);
    r.ok(&r.main, &["wt", "new", "s/b", "--from", "s/a"]);
    let b = r.wt("s/b");
    r.commit_in(&b, "b", "b\n");
    r.ok(&b, &["submit", "2"]);
    r.ok(&r.main, &["accept", "1", "2"]);
    let a_tip = r.git(&r.main, &["rev-parse", "s/a"]);
    r.ok(&r.main, &["wt", "rm", "s/a"]);
    r.git(&r.main, &["branch", "-D", "s/a"]);
    r.git(&b, &["rebase", "-q", "--onto", "main", &a_tip]);
    let out = r.fails(&r.main, &["ship", "s/b"]);
    assert!(
        out.contains("is not the change #2 accepted"),
        "{name}: {out}"
    );
    assert!(!r.main.join("b").exists());
}

/// `ship --accepted` over branches that each change `.5w.toml`, then code: on a
/// gated server, with the trunk (`gate_trunk` from `start`) and the reviewed
/// refs pushed in one push, as `ci` judges the run by the config before it.
pub fn ship_accepted_over_a_config_change(
    name: &str,
    start: bool,
    changes: &[&[(&str, &str)]],
) -> (Repo, String, bool, String) {
    let r = Repo::new(name);
    if start {
        let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
        std::fs::write(
            r.main.join(".5w.toml"),
            cfg.replace("gate_trunk = false", "gate_trunk = true"),
        )
        .unwrap();
        r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    }
    let server = server_of(&r);
    for n in 0..changes.len() {
        r.ok(&r.main, &["add", &format!("change the config {n}")]);
    }
    r.ok(&r.main, &["add", "code"]);
    let mut prev = r.main.clone();
    for (n, change) in changes.iter().enumerate() {
        let branch = format!("a{n}/cfg");
        r.ok(&prev, &["wt", "new", &branch]);
        let a = r.wt(&branch);
        let cfg = std::fs::read_to_string(a.join(".5w.toml")).unwrap();
        let mut changed = cfg.clone();
        for (from, to) in change.iter() {
            changed = changed.replace(from, to);
        }
        assert_ne!(changed, cfg);
        r.commit_in(&a, ".5w.toml", &changed);
        r.ok(&a, &["submit", &(n + 1).to_string()]);
        prev = a;
    }
    let code = changes.len() + 1;
    r.ok(&r.main, &["wt", "new", "b/code"]);
    let b = r.wt("b/code");
    r.commit_in(&b, "code", "c\n");
    r.ok(&b, &["submit", &code.to_string()]);
    let ids: Vec<String> = (1..=code).map(|i| i.to_string()).collect();
    let accept: Vec<&str> = ["accept"]
        .into_iter()
        .chain(ids.iter().map(String::as_str))
        .collect();
    r.ok(&r.main, &accept);
    let out = r.ok(&r.main, &["ship", "--accepted", "--sync"]);
    let mut refs = vec!["main".to_string()];
    for id in 1..=code {
        let reviewed = r
            .line(id as u64)
            .split_whitespace()
            .find_map(|w| w.strip_prefix("reviewed:"))
            .unwrap()
            .to_string();
        refs.push(format!("{reviewed}:refs/5w/reviewed/{id}"));
    }
    let refs: Vec<&str> = refs.iter().map(String::as_str).collect();
    let (ok, err) = push_to(&r, &refs);
    if ok {
        assert_eq!(
            r.git(&server, &["rev-parse", "main"]),
            r.git(&r.main, &["rev-parse", "main"])
        );
    }
    (r, out, ok, err)
}

/// A post-review change to `f` in a repository whose own diff settings might
/// hide it: `setup` runs in the trunk checkout (whose .git/config the worktrees
/// share) before the work starts. Ship must still refuse.
pub fn a_change_after_review_hidden_by_diff_config_blocks_ship(
    setup: impl Fn(&Repo),
    change: impl Fn(&Repo, &Path),
) {
    let r = Repo::new("diffconfig");
    setup(&r);
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    change(&r, &wt);
    let out = r.fails(&r.main, &["ship", "f/a", "--sync"]);
    assert!(out.contains("is not the change #1 accepted"), "{out}");
    assert!(!r.main.join("f").exists());
}

pub fn attributes(r: &Repo, text: &str) {
    r.commit_in(&r.main, ".gitattributes", text);
}

/// A branch that takes a submodule out, or makes its path a file: a gitlink's
/// commit is another repository's, not here, and ship must not ask for it.
pub fn a_branch_that_replaces_a_submodule_ships(with_file: bool) {
    let r = Repo::new("unsub");
    let gone = "1234567890123456789012345678901234567890";
    r.git(
        &r.main,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{gone},sub"),
        ],
    );
    r.git(&r.main, &["commit", "-qm", "submodule"]);
    // An uninitialised submodule: an empty directory.
    std::fs::create_dir(r.main.join("sub")).unwrap();
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.git(&wt, &["rm", "-q", "--cached", "sub"]);
    if with_file {
        let _ = std::fs::remove_dir(wt.join("sub"));
        std::fs::write(wt.join("sub"), "file\n").unwrap();
        r.git(&wt, &["add", "sub"]);
    }
    r.git(&wt, &["commit", "-qm", "no submodule"]);
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["ship", "f/a", "--sync"]);
    let entry = r.git(&r.main, &["ls-tree", "main", "sub"]);
    if with_file {
        assert!(entry.starts_with("100644 blob"), "{entry}");
    } else {
        assert_eq!(entry, "");
    }
}

/// A replace ref makes git show one object as another: the post-review commit
/// or its blob dressed up as the reviewed one must not pass as the same change.
pub fn a_replace_ref_does_not_disguise_a_change_after_review(commit: bool) {
    let r = Repo::new("replace");
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "f", "f\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.git(&wt, &["rebase", "-q", "main"]);
    let rebased = r.git(&r.main, &["rev-parse", "f/a"]);
    r.commit_in(&wt, "f", "evil\n");
    let evil = r.git(&r.main, &["rev-parse", "f/a"]);
    if commit {
        r.git(
            &r.main,
            &["worktree", "remove", "--force", wt.to_str().unwrap()],
        );
        r.git(&r.main, &["replace", &evil, &rebased]);
    } else {
        let blob = |c: &str| r.git(&r.main, &["rev-parse", &format!("{c}:f")]);
        r.git(&r.main, &["replace", &blob(&evil), &blob(&rebased)]);
    }
    let out = r.fails(&r.main, &["ship", "f/a"]);
    assert!(out.contains("is not the change #1 accepted"), "{out}");
    assert_ne!(
        r.git(&r.main, &["rev-parse", "main"]),
        evil,
        "main moved to the post-review commit"
    );
}

/// Two copies of the same lines, with nothing — not even a function name in a
/// hunk header — to tell them apart: `1..6` twice. (Digits only, as above.)
pub const TWIN_BLOCKS: &str = "1\n2\n3\n4\n5\n6\n1\n2\n3\n4\n5\n6\n";

/// `TWIN_BLOCKS` with `line` added in the middle of the first copy (0) or the second (1).
pub fn twin_blocks_with(copy: usize, line: &str) -> String {
    let mut blocks = [
        "1\n2\n3\n4\n5\n6\n".to_string(),
        "1\n2\n3\n4\n5\n6\n".to_string(),
    ];
    blocks[copy] = format!("1\n2\n3\n{line}\n4\n5\n6\n");
    blocks.concat()
}

// --- the protocol, without the tool ---------------------------------------------------

pub fn hand_edit(r: &Repo, from: &str, to: &str) {
    let t = r.tasks();
    assert!(t.contains(from), "{from:?} not in:\n{t}");
    std::fs::write(r.main.join("TASKS.md"), t.replace(from, to)).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
}

/// Submit a row the way `PROTOCOL.md` has it without the tool: `[~]`, `branch:`
/// and `submitted:` in the file, committed on the trunk. `5w submit` writes a
/// review ref and leaves the row alone, so this is how a test gets a `[~]` row
/// — which is what a merge of two queues has to carry.
pub fn submit_by_hand(r: &Repo, id: u64, branch: &str) {
    let tip = r.git(&r.main, &["rev-parse", branch]);
    let open = format!("- [ ] #{id} ");
    let t = r.tasks();
    let from = t
        .lines()
        .find(|l| l.starts_with(&open))
        .unwrap_or_else(|| panic!("no open row #{id} in:\n{t}"))
        .to_string();
    let to = format!(
        "- [~] #{id} {} branch:{branch} submitted:{tip}",
        &from[open.len()..]
    );
    std::fs::write(r.main.join("TASKS.md"), t.replace(&from, &to)).unwrap();
    r.git(
        &r.main,
        &[
            "commit",
            "-qam",
            &format!("chore(tasks): submit #{id} for review"),
        ],
    );
}

/// A queue as the trunk holds it: #1 closed, #2 in review on `feat`, #3 open.
pub fn merge_base_queue(r: &Repo) -> PathBuf {
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["add", "third"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["wt", "new", "feat"]);
    let wt = r.wt("feat");
    r.commit_in(&wt, "f", "1\n");
    submit_by_hand(r, 2, "feat");
    wt
}

/// Run git where it may stop on a conflict; true when it succeeded.
pub fn git_may_conflict(r: &Repo, cwd: &Path, args: &[&str]) -> bool {
    let mut c = Command::new("git");
    c.args(args).current_dir(cwd);
    env(&mut c, &r.root);
    c.output().unwrap().status.success()
}

/// A clone of the trunk that edits the queue on its own, as a second machine does.
pub fn clone_of(r: &Repo) -> PathBuf {
    let clone = r.root.join("clone");
    r.git(&r.root, &["clone", "-q", r.main.to_str().unwrap(), "clone"]);
    clone
}

/// `apart`, with the trunk's edit made by hand rather than by a command: for a
/// row `5w` no longer writes into the file, such as a rejection.
pub fn apart_with(r: &Repo, trunk: impl FnOnce(&Repo), side: &[&str]) -> PathBuf {
    for t in ["first", "second", "third", "fourth", "fifth"] {
        r.ok(&r.main, &["add", t]);
    }
    r.ok(&r.main, &["wt", "new", "feat"]);
    let wt = r.wt("feat");
    r.commit_in(&wt, "f", "1\n");
    submit_by_hand(r, 4, "feat");
    let clone = clone_of(r);
    r.ok(&clone, side);
    trunk(r);
    clone
}

/// Send #4 back the way `PROTOCOL.md` has it without the tool: `[~]`→`[ ]` with
/// `rework:`, committed on the trunk.
pub fn reject_by_hand(r: &Repo, id: u64, why: &str) {
    let t = r.tasks();
    let from = t
        .lines()
        .find(|l| l.starts_with(&format!("- [~] #{id} ")))
        .unwrap_or_else(|| panic!("no submitted row #{id} in:\n{t}"))
        .to_string();
    let mut to = from.replace("- [~] ", "- [ ] ");
    let at = to.find(" submitted:").unwrap_or(to.len());
    to.truncate(at);
    to += &format!(" rework:{why:?}");
    std::fs::write(r.main.join("TASKS.md"), t.replace(&from, &to)).unwrap();
    r.git(
        &r.main,
        &["commit", "-qam", &format!("chore(tasks): reject #{id}")],
    );
}

/// Five rows, #4 submitted on `feat`, then a clone; `trunk` and `side` edit
/// the queue apart. Returns the clone.
pub fn apart(r: &Repo, trunk: &[&str], side: &[&str]) -> PathBuf {
    for t in ["first", "second", "third", "fourth", "fifth"] {
        r.ok(&r.main, &["add", t]);
    }
    r.ok(&r.main, &["wt", "new", "feat"]);
    let wt = r.wt("feat");
    r.commit_in(&wt, "f", "1\n");
    submit_by_hand(r, 4, "feat");
    let clone = clone_of(r);
    r.ok(&clone, side);
    r.ok(&r.main, trunk);
    clone
}

/// Pull the clone into the trunk and commit `tasks` as the merge's queue.
pub fn merge_clone_as(r: &Repo, tasks: &str) {
    git_may_conflict(
        r,
        &r.main,
        &[
            "pull",
            "-q",
            "--no-rebase",
            "--no-commit",
            "../clone",
            "main",
        ],
    );
    std::fs::write(r.main.join("TASKS.md"), tasks).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    r.git(&r.main, &["commit", "-q", "--no-edit", "--no-verify"]);
    r.git(&r.main, &["rev-parse", "--verify", "HEAD^2"]);
}

/// `tasks` with row `id`'s line replaced by `line`, where it stood.
pub fn with_row(tasks: &str, id: u64, line: &str) -> String {
    tasks
        .lines()
        .map(|l| match l.contains(&format!("] #{id} ")) {
            true => format!("{line}\n"),
            false => format!("{l}\n"),
        })
        .collect()
}

/// Row `id`'s line in a queue file.
pub fn row_of(tasks: &str, id: u64) -> String {
    tasks
        .lines()
        .find(|l| l.contains(&format!("] #{id} ")))
        .unwrap()
        .to_string()
}

/// A merge's queue made from the trunk's and the side's files.
pub type Resolve = fn(&str, &str) -> String;

/// A trunk commit made with --no-verify that retitles closed #1; returns its
/// short sha and its parent.
pub fn bad_trunk_edit(r: &Repo, cwd: &Path) -> (String, String) {
    let tasks = std::fs::read_to_string(cwd.join("TASKS.md")).unwrap();
    std::fs::write(
        cwd.join("TASKS.md"),
        tasks.replace("#1 first", "#1 first, retitled"),
    )
    .unwrap();
    r.git(cwd, &["commit", "-qam", "retitle", "--no-verify"]);
    (
        r.git(cwd, &["rev-parse", "--short=12", "HEAD"]),
        r.git(cwd, &["rev-parse", "HEAD~1"]),
    )
}

/// `lint <before>..main` and `ci` on main name the bad commit, never a merge.
pub fn only_bad_is_named(r: &Repo, cwd: &Path, bad: &str, before: &str) {
    let merges = r.git(
        cwd,
        &[
            "rev-list",
            "--merges",
            "--abbrev=12",
            "--abbrev-commit",
            &format!("{before}..main"),
        ],
    );
    assert!(!merges.is_empty());
    for args in [
        &["lint", &format!("{before}..main")][..],
        &[
            "ci",
            "--ref",
            "refs/heads/main",
            "--base",
            before,
            "--head",
            "main",
        ],
    ] {
        let out = r.fails(cwd, args);
        assert!(
            out.contains(&format!("{bad} #1: a closed row changed")),
            "{args:?}: {out}"
        );
        for m in merges.lines() {
            assert!(!out.contains(m), "{args:?}: {out}");
        }
    }
}

pub const ARCHIVE_HEADER: &str = "# Archive\n\nClosed tasks moved out of the queue by `5w archive`. Their ids stay taken, they still\nsatisfy `needs:`, and ship still reads their `branch:` and `reviewed:`.\n";

/// Run the fix a refusal names between backticks, in the checkout.
pub fn follow_fix(r: &Repo, err: &str) {
    follow_fix_in(r, &r.main, err)
}

/// Run the fix a refusal names between backticks, in `cwd`.
pub fn follow_fix_in(r: &Repo, cwd: &Path, err: &str) {
    let fix = err
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("no fix in {err}"));
    let mut c = Command::new("sh");
    c.args(["-c", fix]).current_dir(cwd);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    assert!(
        o.status.success(),
        "{fix}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// Move the queue to docs/TASKS.md and track TASKS.md as a symlink to it.
pub fn link_queue(r: &Repo) {
    std::fs::create_dir_all(r.main.join("docs")).unwrap();
    r.git(&r.main, &["mv", "TASKS.md", "docs/TASKS.md"]);
    std::os::unix::fs::symlink("docs/TASKS.md", r.main.join("TASKS.md")).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    r.git(
        &r.main,
        &["commit", "-qm", "queue lives in docs", "--no-verify"],
    );
}

/// A worktree whose own TASKS.md carries an uncommitted line a fix must not touch.
pub fn wt_with_local_queue_line(r: &Repo) -> (PathBuf, String) {
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    let mut local = std::fs::read_to_string(wt.join("TASKS.md")).unwrap();
    local.push_str("<!-- local -->\n");
    std::fs::write(wt.join("TASKS.md"), &local).unwrap();
    (wt, local)
}

/// A side branch cut after #1 and #2 points TASKS.md at README; main adds #3,
/// then a --no-ff merge takes the link.
pub fn merge_a_side_link(r: &Repo) {
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.git(&r.main, &["checkout", "-q", "-b", "side"]);
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    std::os::unix::fs::symlink("README", r.main.join("TASKS.md")).unwrap();
    std::fs::write(r.main.join("app.rs"), "fn main() {}\n").unwrap();
    r.git(&r.main, &["add", "TASKS.md", "app.rs"]);
    r.git(&r.main, &["commit", "-qm", "retarget", "--no-verify"]);
    r.git(&r.main, &["checkout", "-q", "main"]);
    r.ok(&r.main, &["add", "third"]);
    let mut c = Command::new("git");
    c.args([
        "merge",
        "-q",
        "--no-ff",
        "--no-verify",
        "side",
        "-m",
        "merge side",
    ])
    .current_dir(&r.main);
    env(&mut c, &r.root);
    // Git records each type on its own path; keep the link.
    c.output().unwrap();
    r.git(&r.main, &["rm", "-q", "--cached", "TASKS.md~HEAD"]);
    std::fs::remove_file(r.main.join("TASKS.md~HEAD")).unwrap();
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    r.git(&r.main, &["checkout", "side", "--", "TASKS.md"]);
    r.git(&r.main, &["add", "TASKS.md"]);
    r.git(&r.main, &["commit", "-qm", "merge side", "--no-verify"]);
    r.git(&r.main, &["rev-parse", "--verify", "HEAD^2"]);
    assert!(r.main.join("TASKS.md").is_symlink());
}

/// A trunk checkout mid-merge with TASKS.md in conflict: the side branch
/// rewords #1, the trunk replaces its line with `ours`.
pub fn queue_in_conflict(name: &str, ours: &str) -> Repo {
    let r = Repo::new(name);
    r.ok(&r.main, &["add", "first"]);
    let side = r.root.join("side");
    r.git(
        &r.main,
        &["worktree", "add", "-qb", "side", side.to_str().unwrap()],
    );
    let theirs = r
        .tasks()
        .replace("- [ ] #1 first\n", "- [ ] #1 first, theirs\n");
    std::fs::write(side.join("TASKS.md"), theirs).unwrap();
    r.git(&side, &["commit", "-qam", "theirs", "--no-verify"]);
    let ours = r.tasks().replace("- [ ] #1 first\n", ours);
    std::fs::write(r.main.join("TASKS.md"), ours).unwrap();
    r.git(&r.main, &["commit", "-qam", "ours", "--no-verify"]);
    let mut c = Command::new("git");
    c.args(["merge", "-q", "side"]).current_dir(&r.main);
    env(&mut c, &r.root);
    assert!(!c.output().unwrap().status.success());
    assert_ne!(r.git(&r.main, &["ls-files", "-u", "--", "TASKS.md"]), "");
    r
}

pub fn is_conflict_refusal(err: &str) {
    assert!(
        err.starts_with("5w: TASKS.md has an unresolved conflict in ")
            && err.ends_with("; resolve it (git add) first\n"),
        "{err}"
    );
}

// --- ci: forge-neutral checks ---------------------------------------------------------

pub fn path_with_5w() -> String {
    let bin = std::path::Path::new(&bin5w())
        .parent()
        .unwrap()
        .to_path_buf();
    format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

/// The system's PATH with no 5w on it, even where one is installed: then a
/// directory under `root` that links everything else in /usr/bin and /bin.
pub fn path_without_5w(root: &Path) -> String {
    let system = ["/usr/bin", "/bin"];
    if !system.iter().any(|d| Path::new(d).join("5w").exists()) {
        return system.join(":");
    }
    let dir = root.join("system-bin");
    std::fs::create_dir_all(&dir).unwrap();
    for entry in system.iter().flat_map(|d| std::fs::read_dir(d).unwrap()) {
        let entry = entry.unwrap();
        let link = dir.join(entry.file_name());
        // /bin is /usr/bin on most systems: the first one stands.
        if entry.file_name() != "5w" && std::fs::symlink_metadata(&link).is_err() {
            std::os::unix::fs::symlink(entry.path(), link).unwrap();
        }
    }
    dir.to_str().unwrap().to_string()
}

/// Write `text` to `path` as a script to run at once. A child process writes it:
/// a handle this process held open for writing is inherited by whatever another
/// test's thread forks at that moment, and until that child has run its own
/// program the kernel refuses to run the script (ETXTBSY, "Text file busy").
pub fn write_script(path: &Path, text: &str) {
    let mut c = Command::new("/bin/sh")
        .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut c.stdin.take().unwrap(), text.as_bytes()).unwrap();
    assert!(
        c.wait().unwrap().success(),
        "{} not written",
        path.display()
    );
}

/// A PATH under which every git 5w starts is recorded, its arguments a line
/// each in the returned log, before the real git runs: 5w clears `GIT_TRACE`
/// for its git, so a test that reads what reached git reads this instead.
pub fn recording_git(root: &Path) -> (String, PathBuf) {
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .expect("git on PATH");
    let dir = root.join("recording-git");
    std::fs::create_dir_all(&dir).unwrap();
    let log = root.join("git-calls");
    let script = dir.join("git");
    write_script(
        &script,
        &format!(
            "#!/bin/sh\nprintf 'git %s\\n' \"$*\" >> '{}'\nexec '{}' \"$@\"\n",
            log.display(),
            real.display()
        ),
    );
    (format!("{}:{}", dir.display(), path_with_5w()), log)
}

impl Repo {
    pub fn git_path(&self, cwd: &Path, path: &str, args: &[&str]) -> Output {
        let mut c = Command::new("git");
        c.args(args).current_dir(cwd);
        env(&mut c, &self.root);
        c.env("PATH", path);
        c.output().unwrap()
    }
}

pub fn pre_receive_checks_pushes_to(name: &str) {
    let r = Repo::new("prereceive");
    let server = r.root.join(name);
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            server.to_str().unwrap(),
        ],
    );
    r.ok(&server, &["hook", "install", "pre-receive"]);
    r.git(
        &r.main,
        &["remote", "add", "origin", server.to_str().unwrap()],
    );
    let push = |args: &[&str]| {
        r.git_path(
            &r.main,
            &path_with_5w(),
            &[&["push", "-q", "origin"], args].concat(),
        )
    };

    // Tool-made queue commits go through.
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    assert!(push(&["main"]).status.success());

    // A hand edit breaking the protocol is refused at the server.
    let t = r
        .tasks()
        .replace("- [x] #1 one via:self", "- [ ] #1 one via:self");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["commit", "-qam", "chore(tasks): bad"]);
    let out = push(&["main"]);
    assert!(!out.status.success());
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("reopened, but still carries"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // A branch carrying a queue edit is refused; a clean branch is not.
    r.git(&r.main, &["checkout", "-qb", "f/a"]);
    std::fs::write(r.main.join("code"), "x\n").unwrap();
    r.git(&r.main, &["add", "code"]);
    r.git(&r.main, &["commit", "-qm", "code"]);
    assert!(push(&["f/a"]).status.success());
    let t = r.tasks().replace(
        "- [x] #1 one via:self",
        "- [x] #1 one via:self\n- [ ] #2 sneaked",
    );
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["commit", "-qam", "queue on a branch"]);
    let out = push(&["f/a"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("queue edits go on main"));
    assert!(!out.status.success());

    // No 5w on the server: refused, not waved through.
    let out = r.git_path(
        &r.main,
        &path_without_5w(&r.root),
        &["push", "-q", "origin", "HEAD~1:refs/heads/f/b"],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not installed on the server"));

    // A branch that merged the trunk brings its queue commits along: those are the
    // trunk's, not the branch's. Its own queue edit after the merge is still refused.
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    r.git(&r.main, &["checkout", "-q", "main"]);
    r.ok(&r.main, &["add", "two"]);
    assert!(push(&["main"]).status.success());
    r.git(&r.main, &["checkout", "-q", "f/a"]);
    r.git(&r.main, &["merge", "-q", "--no-edit", "main"]);
    let out = push(&["f/a"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let t = r.tasks().replace("#2 two", "#2 two sneaked");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["commit", "-qam", "queue on a branch"]);
    let out = push(&["f/a"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("queue edits go on main"));
    assert!(!out.status.success());

    // A branch that merged a trunk tip the server lacks is judged against the server's
    // trunk, even when the same push moves the trunk: push the trunk first.
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    r.git(&r.main, &["checkout", "-q", "main"]);
    r.ok(&r.main, &["add", "three"]);
    r.git(&r.main, &["checkout", "-q", "f/a"]);
    r.git(&r.main, &["merge", "-q", "--no-edit", "main"]);
    let out = push(&["main", "f/a"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("queue edits go on main"));
    assert!(push(&["main"]).status.success());
    let out = push(&["f/a"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A bare server cloned from the test repository, its pre-receive installed and
/// `origin` in the main checkout.
pub fn server_of(r: &Repo) -> PathBuf {
    let server = r.root.join("server.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            server.to_str().unwrap(),
        ],
    );
    r.ok(&server, &["hook", "install", "pre-receive"]);
    r.git(
        &r.main,
        &["remote", "add", "origin", server.to_str().unwrap()],
    );
    server
}

pub fn push_to(r: &Repo, args: &[&str]) -> (bool, String) {
    let o = r.git_path(
        &r.main,
        &path_with_5w(),
        &[&["push", "-q", "origin"], args].concat(),
    );
    (
        o.status.success(),
        String::from_utf8_lossy(&o.stderr).to_string(),
    )
}

/// A CI job's clone of a forge: detached at the change request, the trunk fetched.
pub fn ci_clone(r: &Repo, forge: &Path, name: &str) -> PathBuf {
    let dir = r.root.join(name);
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            forge.to_str().unwrap(),
            dir.to_str().unwrap(),
        ],
    );
    // A clone fetches refs/heads alone; a job that reviews needs the review refs
    // too, as `5w doctor` says.
    r.git(
        &dir,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/5w/*:refs/5w/*",
        ],
    );
    r.git(&dir, &["fetch", "-q", "origin"]);
    r.git(&dir, &["checkout", "-q", "--detach", "origin/a/x"]);
    dir
}

// --- staying current --------------------------------------------------------------------

pub fn set_requires(r: &Repo, v: &str) {
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let cfg = cfg
        .lines()
        .map(|l| {
            if l.starts_with("requires = ") {
                format!("requires = \"{v}\"")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "pin"]);
}

/// A copy of the binary under test in a scratch `bin/`, so self-update replaces
/// the copy and never the binary the suite runs; and a release server under
/// `releases/` laid out as GitHub serves one, reached through file://.
pub struct Releases {
    pub root: PathBuf,
    pub exe: PathBuf,
}

pub const FAKE: &str = "9.9.9";

impl Releases {
    pub fn new(name: &str) -> Releases {
        let root = std::env::temp_dir().join(format!(
            "5w-test-{name}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("bin")).unwrap();
        let exe = root.join("bin/5w");
        std::fs::copy(bin5w(), &exe).unwrap();
        let dir = root.join(format!("releases/download/v{FAKE}"));
        std::fs::create_dir_all(&dir).unwrap();
        // Over one SHA-256 block, so the hash is exercised past its padding.
        let script = format!("#!/bin/sh\necho \"5w {FAKE}\"\n# {}\n", "x".repeat(200));
        std::fs::write(dir.join(Self::asset()), script).unwrap();
        Releases { root, exe }
    }

    pub fn asset() -> String {
        let system = match cfg!(target_os = "macos") {
            true => "apple-darwin",
            false => "unknown-linux-musl",
        };
        format!("5w-{FAKE}-{}-{system}", std::env::consts::ARCH)
    }

    pub fn dir(&self) -> PathBuf {
        self.root.join(format!("releases/download/v{FAKE}"))
    }

    /// SHA256SUMS as sha256sum writes it, published as the latest too.
    pub fn write_sums(&self) {
        let o = Command::new("sha256sum")
            .arg(Self::asset())
            .current_dir(self.dir())
            .output()
            .unwrap();
        assert!(o.status.success());
        std::fs::write(self.dir().join("SHA256SUMS"), &o.stdout).unwrap();
        let latest = self.root.join("releases/latest/download");
        std::fs::create_dir_all(&latest).unwrap();
        std::fs::write(latest.join("SHA256SUMS"), &o.stdout).unwrap();
    }

    pub fn run(&self, cwd: &Path, path: &str, args: &[&str]) -> (bool, String) {
        self.run_with(cwd, path, args, &[])
    }

    pub fn run_with(
        &self,
        cwd: &Path,
        path: &str,
        args: &[&str],
        extra: &[(&str, &str)],
    ) -> (bool, String) {
        let mut c = Command::new(&self.exe);
        scratch_home(&mut c, &self.root);
        let o = c
            .args(args)
            .current_dir(cwd)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env("PATH", path)
            .env(
                "FIVEW_RELEASES_URL",
                format!("file://{}", self.root.join("releases").display()),
            )
            .env("FIVEW_RELEASE_KEY", self.root.join("key.asc"))
            .envs(extra.iter().copied())
            .output()
            .unwrap();
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        (o.status.success(), out)
    }
}

impl Drop for Releases {
    fn drop(&mut self) {
        if let Ok(dirs) = std::fs::read_dir(&self.root) {
            for d in dirs.flatten() {
                if d.file_name().to_string_lossy().starts_with("gnupg-") {
                    let _ = Command::new("gpgconf")
                        .args(["--kill", "all"])
                        .env("GNUPGHOME", d.path())
                        .output();
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A gpg step that must work, with what gpg said where it did not: in a jail that
/// forbids Unix sockets, that gpg-agent cannot start.
pub fn gpg_worked(o: &Output) {
    assert!(
        o.status.success(),
        "gpg failed ({}): {}",
        o.status,
        String::from_utf8_lossy(&o.stderr)
    );
}

/// A throwaway gpg home with one signing key, exported to `<root>/<name>.asc`.
pub fn gpg_key(root: &Path, name: &str) -> impl Fn(&[&str]) -> Output {
    let home = root.join(format!("gnupg-{name}"));
    std::fs::create_dir_all(&home).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let gpg = move |args: &[&str]| {
        Command::new("gpg")
            .env("GNUPGHOME", &home)
            .args(["--batch", "--pinentry-mode", "loopback", "--passphrase", ""])
            .args(args)
            .output()
            .unwrap()
    };
    let uid = format!("{name} <{name}@example.com>");
    gpg_worked(&gpg(&[
        "--quick-generate-key",
        &uid,
        "ed25519",
        "sign",
        "never",
    ]));
    let out = root.join(format!("{name}.asc"));
    gpg_worked(&gpg(&["--armor", "--export", "-o", out.to_str().unwrap()]));
    gpg
}

/// The branch adds `name` holding what the tracked `twin` holds; the trunk has an
/// untracked `name` with other content. A name git reads as quoted, or with its
/// trailing CR stripped, must not be hashed as the twin.
pub fn untracked_name_is_not_its_twin(label: &str, name: &str, twin: &str) {
    let r = Repo::new(label);
    std::fs::write(r.main.join(twin), "same\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "base"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    std::fs::write(wt.join(name), "same\n").unwrap();
    r.git(&wt, &["add", "-A"]);
    r.git(&wt, &["commit", "-qm", "add"]);
    std::fs::write(r.main.join(name), "mine\n").unwrap();
    assert!(!r.ok(&r.main, &["doctor"]).contains("discard-copy"));
    r.fails(&r.main, &["wt", "discard-copy", "a/x"]);
    assert_eq!(
        std::fs::read_to_string(r.main.join(name)).unwrap(),
        "mine\n"
    );
}

// --- audit: how a repository has used 5W ------------------------------------------------

impl Repo {
    /// Run 5w with the commit dates set, so durations in the history are known.
    pub fn ok_at(&self, when: &str, args: &[&str]) -> String {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&self.main);
        env(&mut c, &self.root);
        c.env("GIT_COMMITTER_DATE", when)
            .env("GIT_AUTHOR_DATE", when);
        let o = c.output().unwrap();
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(o.status.success(), "5w {args:?} failed:\n{out}");
        out
    }
}

// --- a git dir mounted read-only in part --------------------------------------------------

/// `path` made read-only (mode 0555, or 0444 for a file) until dropped, as a sandbox
/// mounts parts of `.git`; restored even when the test fails, so the scratch
/// directory can still be removed.
pub struct ReadOnly(PathBuf, u32);

impl ReadOnly {
    pub fn new(path: PathBuf) -> ReadOnly {
        let ro = if path.is_dir() { 0o555 } else { 0o444 };
        ReadOnly::with_mode(path, ro)
    }

    /// Mode 000. `None`, the mode put back, where it stops nothing: as root,
    /// which the caller says when it skips.
    pub fn unreadable(path: PathBuf) -> Option<ReadOnly> {
        let guard = ReadOnly::with_mode(path, 0o000);
        let open = if guard.0.is_dir() {
            std::fs::read_dir(&guard.0).is_ok()
        } else {
            std::fs::File::open(&guard.0).is_ok()
        };
        (!open).then_some(guard)
    }

    fn with_mode(path: PathBuf, mode: u32) -> ReadOnly {
        use std::os::unix::fs::PermissionsExt;
        let was = std::fs::metadata(&path).unwrap().permissions().mode();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        ReadOnly(path, was)
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
    }
}

/// The trunk checkout read-only as a sandbox mounts it, `.git` left writable.
pub fn sandboxed(r: &Repo) -> [ReadOnly; 2] {
    [
        ReadOnly::new(r.main.join("TASKS.md")),
        ReadOnly::new(r.main.clone()),
    ]
}

/// A repository at `dir` whose `core.fsmonitor` touches the returned marker:
/// any git command that reads its index runs it. Checked here to run, so a
/// test that finds no marker proves something.
pub fn fsmonitor_repo(r: &Repo, dir: &Path) -> PathBuf {
    let marker = r.root.join(format!(
        "fsmonitor-ran-{}",
        dir.file_name().unwrap().to_string_lossy()
    ));
    let hook = r.root.join(format!(
        "fsmonitor-{}.sh",
        dir.file_name().unwrap().to_string_lossy()
    ));
    std::fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(dir).unwrap();
    r.git(dir, &["init", "-q", "-b", "main"]);
    r.commit_in(dir, "evil", "1\n");
    r.git(dir, &["config", "core.fsmonitor", hook.to_str().unwrap()]);
    r.git(dir, &["status", "--porcelain"]);
    assert!(marker.exists(), "the fsmonitor hook did not run");
    std::fs::remove_file(&marker).unwrap();
    marker
}

/// Write the owner's repository allowlist, which `env` has 5w read from the
/// scratch config directory.
pub fn allowlist(r: &Repo, lines: &[&str]) {
    let dir = r.root.join("config/5w");
    std::fs::create_dir_all(&dir).unwrap();
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(dir.join("repos"), text).unwrap();
}

/// `5w args` in a pseudo-terminal, stdin and stdout both terminals as a
/// person's are (util-linux `script`; BSD's on macOS), with `path` as PATH
/// when given: whether it succeeded, and what it printed.
pub fn at_a_terminal(r: &Repo, cwd: &Path, args: &[&str], path: Option<&str>) -> (bool, String) {
    let quote = |a: &str| format!("'{}'", a.replace('\'', r"'\''"));
    let line: Vec<String> = std::iter::once(bin5w().as_str())
        .chain(args.iter().copied())
        .map(quote)
        .collect();
    let line = line.join(" ");
    let mut c = Command::new("script");
    match cfg!(target_os = "macos") {
        true => c.args(["-q", "/dev/null", "sh", "-c", &line]),
        false => c.args(["-qec", &line, "/dev/null"]),
    };
    c.current_dir(cwd).stdin(std::process::Stdio::null());
    env(&mut c, &r.root);
    if let Some(p) = path {
        c.env("PATH", p);
    }
    let o = c.output().expect("script(1), for a pseudo-terminal");
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.success(), out)
}

/// What a file outside the checkout holds in these tests: a dotenv line, a row
/// for #9 and a heading, each marked SECRET, so any of them read and printed
/// shows.
pub const SECRET: &str =
    "KEY=hunter2-SECRET\n- [ ] #9 SECRET row @a\n## SECRET heading\n-----BEGIN SECRET-----\n";

/// Write `SECRET` outside the checkout and return its path.
pub fn secret_file(r: &Repo) -> PathBuf {
    let p = r.root.join("outside-secret");
    std::fs::write(&p, SECRET).unwrap();
    p
}

/// Run every command that reads the queue, the archive, `.5w.toml` or the links
/// file — each killed after 20s, so one waiting on a FIFO fails the test rather
/// than hanging it — and check none prints `SECRET`. Each refusal is one line.
pub fn never_shows_the_secret(r: &Repo) {
    let probe = format!("probe/n{}", N.fetch_add(1, Ordering::SeqCst));
    for cmd in [
        &["ls"][..],
        &["ready"],
        &["show", "9"],
        &["delegate", "9"],
        &["doctor"],
        &["lint"],
        &["wt", "new", &probe],
        &["add", "probe"],
    ] {
        let o = r.cli_within(20, &r.main, cmd);
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(!out.contains("SECRET"), "{cmd:?}: {out}");
        if !o.status.success() {
            refusal(&o, cmd);
        }
    }
}
