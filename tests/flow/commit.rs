//! `5w commit`: a commit in a 5w worktree, made by 5w for a caller who cannot
//! make it there, and everything it refuses to do on that caller's behalf.

use crate::common::*;
use std::os::unix::fs::PermissionsExt;

fn write(dir: &Path, name: &str, text: &str) {
    if let Some(p) = Path::new(name).parent() {
        std::fs::create_dir_all(dir.join(p)).unwrap();
    }
    std::fs::write(dir.join(name), text).unwrap();
}

fn executable(path: &Path, text: &str) {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).unwrap();
    }
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn harden(r: &Repo) {
    allowlist(r, &[r.main.to_str().unwrap()]);
}

/// A hardened repository with a worktree for `branch`, and its path.
fn with_worktree(name: &str, branch: &str) -> (Repo, PathBuf) {
    let r = Repo::new(name);
    r.ok(&r.main, &["wt", "new", branch]);
    let wt = r.wt(branch);
    harden(&r);
    (r, wt)
}

fn tip(r: &Repo, branch: &str) -> String {
    r.git(&r.main, &["rev-parse", &format!("refs/heads/{branch}")])
}

fn staged(r: &Repo, wt: &Path) -> String {
    r.git(wt, &["diff", "--cached", "--name-only"])
}

fn head_files(r: &Repo, wt: &Path) -> String {
    r.git(wt, &["show", "--name-only", "--format=", "HEAD"])
}

/// `5w args` from `cwd` with `path` as PATH.
fn cli_path(r: &Repo, cwd: &Path, path: &str, args: &[&str]) -> Output {
    let mut c = Command::new(bin5w());
    c.args(args).current_dir(cwd);
    env(&mut c, &r.root);
    c.env("PATH", path);
    c.output().unwrap()
}

#[test]
fn commit_from_the_primary_commits_in_the_worktree_holding_the_branch() {
    let r = Repo::new("commit-named");
    r.ok(&r.main, &["add", "code"]);
    r.ok(&r.main, &["wt", "new", "work/task-1"]);
    harden(&r);
    let wt = r.wt("work/task-1");
    write(&wt, "new.txt", "n\n");
    write(&wt, "README", "changed\n");
    let out = r.ok(
        &r.main,
        &["commit", "work/task-1", "-m", "add new", "--all"],
    );
    let sha = tip(&r, "work/task-1");
    assert!(
        out.contains(&sha[..12])
            && out.contains("add new")
            && out.contains("5w submit 1 work/task-1"),
        "{out}"
    );
    assert_eq!(out.trim().lines().count(), 1, "{out}");
    assert_eq!(r.git(&wt, &["log", "-1", "--format=%s"]), "add new");
    assert_eq!(r.git(&wt, &["show", "HEAD:new.txt"]), "n");
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

#[test]
fn commit_refuses_unless_hardened_and_runs_no_git_where_the_caller_stands() {
    let r = Repo::new("commit-unhardened");
    r.ok(&r.main, &["wt", "new", "s/u"]);
    let wt = r.wt("s/u");
    write(&wt, "f", "f\n");
    let (path, log) = recording_git(&r.root);
    for cwd in [&wt, &r.main] {
        let o = cli_path(&r, cwd, &path, &["commit", "s/u", "-m", "m", "--all"]);
        let err = refusal(&o, &["commit"]);
        assert!(
            err.contains("runs only hardened") && err.contains(".config/5w/repos"),
            "{err}"
        );
    }
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(calls, "", "git ran unhardened");
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "?? f");
    // Help still answers.
    assert!(
        r.ok(&wt, &["commit", "--help"])
            .contains("usage: 5w commit")
    );
}

#[test]
fn commit_inside_the_worktree_takes_its_branch_and_only_the_paths_named() {
    let (r, wt) = with_worktree("commit-here", "s/a");
    write(&wt, "src/x", "x\n");
    write(&wt, "src/y", "y\n");
    write(&wt, "z", "z\n");
    let out = r.ok(&wt.join("src"), &["commit", "-m", "only x", "--", "x"]);
    assert!(out.contains("s/a") && out.contains("only x"), "{out}");
    assert_eq!(head_files(&r, &wt), "src/x");
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "?? src/y\n?? z");
    r.ok(&wt, &["commit", "-m", "src", "--", "src"]);
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "?? z");
    // --all: tracked changes, deletions, untracked files not ignored, an exec bit.
    write(&wt, ".gitignore", "*.log\n");
    write(&wt, "debug.log", "noise\n");
    executable(&wt.join("run.sh"), "#!/bin/sh\n");
    std::fs::remove_file(wt.join("README")).unwrap();
    r.ok(&wt, &["commit", "-m", "the rest", "--all"]);
    let files = r.git(&wt, &["show", "--name-status", "--format=", "HEAD"]);
    assert_eq!(
        files, "A\t.gitignore\nD\tREADME\nA\trun.sh\nA\tz",
        "{files}"
    );
    assert!(
        r.git(&wt, &["ls-files", "-s", "run.sh"])
            .starts_with("100755")
    );
    assert_eq!(
        r.git(&wt, &["status", "--porcelain", "--ignored"]),
        "!! debug.log"
    );
    assert!(
        r.refuses(&wt, &["commit", "-m", "again", "--all"])
            .contains("nothing to commit")
    );
    assert!(
        r.refuses(&wt, &["commit", "-m", "log", "--", "debug.log"])
            .contains("nothing to commit")
    );
}

#[test]
fn commit_reads_every_path_literally_and_every_message_as_a_message() {
    let (r, wt) = with_worktree("commit-literal", "s/lit");
    for f in ["a", "b", "[ab]", "-n", "x"] {
        write(&wt, f, "1\n");
    }
    let before = tip(&r, "s/lit");
    for magic in [":(top)a", ":/", ":(exclude)x", "*", ":(glob)*"] {
        let err = r.refuses(&r.main, &["commit", "s/lit", "-m", "m", "--", magic]);
        assert!(err.contains("is no file"), "{magic}: {err}");
    }
    assert_eq!(tip(&r, "s/lit"), before);
    assert_eq!(staged(&r, &wt), "");
    r.ok(
        &r.main,
        &["commit", "s/lit", "-m", "--amend", "--", "[ab]", "-n"],
    );
    assert_eq!(head_files(&r, &wt), "-n\n[ab]");
    assert_eq!(r.git(&wt, &["log", "-1", "--format=%B"]), "--amend");
    r.ok(
        &r.main,
        &["commit", "s/lit", "-m", "-subject", "-m", "body", "--", "a"],
    );
    assert_eq!(
        r.git(&wt, &["log", "-1", "--format=%B"]),
        "-subject\n\nbody"
    );
    for flag in [
        "--amend",
        "-a",
        "-F",
        "-e",
        "--author=x <x@x>",
        "--no-verify",
    ] {
        let err = r.refuses(&r.main, &["commit", "s/lit", flag, "-m", "m", "--", "b"]);
        assert!(err.contains("unknown flag"), "{flag}: {err}");
    }
    assert!(
        r.refuses(&r.main, &["commit", "s/lit", "-m", "", "--", "b"])
            .contains("needs a message")
    );
    assert!(
        r.refuses(&r.main, &["commit", "s/lit", "-m", "m"])
            .contains("--all, or -- <path>")
    );
    assert_eq!(staged(&r, &wt), "");
}

#[test]
fn commit_handles_any_byte_in_a_name() {
    use std::os::unix::ffi::OsStrExt;
    let (r, wt) = with_worktree("commit-bytes", "s/b");
    let odd = std::ffi::OsStr::from_bytes(b"odd-\xff\n");
    std::fs::write(wt.join(odd), "o\n").unwrap();
    write(&wt, "ok", "ok\n");
    r.ok(&wt, &["commit", "-m", "ok", "--", "ok"]);
    assert_eq!(head_files(&r, &wt), "ok");
    r.ok(&wt, &["commit", "-m", "odd", "--all"]);
    let mut c = Command::new("git");
    c.args(["ls-files", "-z"]).current_dir(&wt);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    assert!(o.stdout.windows(6).any(|w| w == b"odd-\xff\n"));
}

#[test]
fn commit_refuses_a_path_that_leaves_the_worktree() {
    let (r, wt) = with_worktree("commit-escape", "s/esc");
    let outside = r.root.join("outside");
    write(&outside, "secret", "s\n");
    write(&outside, "x", "outside x\n");
    write(&r.main, "primary-file", "p\n");
    write(&wt, "ok", "ok\n");
    std::os::unix::fs::symlink(&outside, wt.join("out")).unwrap();
    std::os::unix::fs::symlink(outside.join("secret"), wt.join("leaf")).unwrap();
    let before = tip(&r, "s/esc");
    let abs = outside.join("secret");
    for (path, says) in [
        ("../outside/secret", "outside the worktree"),
        ("../repo/primary-file", "outside the worktree"),
        (abs.to_str().unwrap(), "outside the worktree"),
        ("out/secret", "leads through a symlink"),
        ("leaf", "points outside"),
        ("out", "points outside"),
        (".git", "in .git"),
    ] {
        let err = r.refuses(&r.main, &["commit", "s/esc", "-m", "m", "--", "ok", path]);
        assert!(err.contains(says), "{path}: {err}");
    }
    assert!(
        r.refuses(&wt, &["commit", "-m", "m", "--all"])
            .contains("points outside")
    );
    assert_eq!(tip(&r, "s/esc"), before);
    assert_eq!(staged(&r, &wt), "");
    std::fs::remove_file(wt.join("out")).unwrap();
    std::fs::remove_file(wt.join("leaf")).unwrap();
    // A tracked directory swapped for a link to an outside one: git lists
    // `sub/x` as deleted; the open finds the link on the way and refuses.
    write(&wt, "sub/x", "inside x\n");
    std::os::unix::fs::symlink("ok", wt.join("inner")).unwrap();
    r.ok(&wt, &["commit", "-m", "m", "--all"]);
    assert_eq!(
        r.git(&wt, &["ls-files", "-s", "inner"]).split(' ').next(),
        Some("120000")
    );
    let before = tip(&r, "s/esc");
    std::fs::remove_dir_all(wt.join("sub")).unwrap();
    std::os::unix::fs::symlink(&outside, wt.join("sub")).unwrap();
    let err = r.refuses(&wt, &["commit", "-m", "m", "--", "sub/x"]);
    assert!(err.contains("leads through a symlink"), "{err}");
    assert_eq!(tip(&r, "s/esc"), before);
    assert_eq!(r.git(&wt, &["show", "HEAD:sub/x"]), "inside x");
}

#[test]
fn commit_all_refuses_rather_than_skips_a_submodule_a_nested_repository_or_a_fifo() {
    let (r, wt) = with_worktree("commit-odd", "s/odd");
    write(&wt, "pipe", "p\n");
    let before = tip(&r, "s/odd");
    // A submodule's entry whose directory is gone: a submodule change, not a deletion.
    r.git(
        &wt,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{before},sub"),
        ],
    );
    r.git(&wt, &["commit", "-q", "-m", "gitlink"]);
    let before = tip(&r, "s/odd");
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(err.contains("sub is a submodule"), "{err}");
    r.git(&wt, &["rm", "-q", "--cached", "sub"]);
    r.git(&wt, &["commit", "-q", "-m", "no gitlink"]);
    assert_ne!(tip(&r, "s/odd"), before);
    r.git(
        &r.root,
        &["init", "-q", wt.join("nested").to_str().unwrap()],
    );
    write(&wt, "nested/n", "n\n");
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(err.contains("is a repository inside"), "{err}");
    std::fs::remove_dir_all(wt.join("nested")).unwrap();
    // A tracked file swapped for a FIFO (git lists no untracked one).
    r.ok(&wt, &["commit", "-m", "pipe", "--", "pipe"]);
    let before2 = tip(&r, "s/odd");
    std::fs::remove_file(wt.join("pipe")).unwrap();
    let fifo = Command::new("mkfifo")
        .arg(wt.join("pipe"))
        .status()
        .unwrap();
    assert!(fifo.success());
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(err.contains("pipe is not a regular file"), "{err}");
    assert_eq!(tip(&r, "s/odd"), before2);
    assert_eq!(staged(&r, &wt), "");
}

#[test]
fn commit_refuses_anything_but_a_5w_worktree_on_a_branch_it_ships() {
    let (r, wt) = with_worktree("commit-where", "s/w");
    write(&wt, "f", "f\n");
    let before = tip(&r, "s/w");
    write(&r.main, "loose", "l\n");
    assert!(
        r.refuses(&r.main, &["commit", "-m", "m", "--all"])
            .contains("primary checkout")
    );
    assert!(
        r.refuses(&wt, &["commit", "main", "-m", "m", "--all"])
            .contains("primary checkout")
    );
    std::fs::remove_file(r.main.join("loose")).unwrap();
    r.git(&r.main, &["switch", "-q", "-c", "feature"]);
    write(&r.main, "loose", "l\n");
    assert!(
        r.refuses(&wt, &["commit", "feature", "-m", "m", "--all"])
            .contains("primary checkout")
    );
    std::fs::remove_file(r.main.join("loose")).unwrap();
    let trunk = r.root.join("wt/trunk");
    r.git(
        &r.main,
        &["worktree", "add", "-q", trunk.to_str().unwrap(), "main"],
    );
    write(&trunk, "t", "t\n");
    assert!(
        r.refuses(&r.main, &["commit", "main", "-m", "m", "--all"])
            .contains("is the trunk")
    );
    r.git(
        &r.main,
        &["worktree", "remove", "--force", trunk.to_str().unwrap()],
    );
    r.git(&r.main, &["switch", "-q", "main"]);
    r.ok(&r.main, &["wt", "new", "staging"]);
    r.git(
        &r.main,
        &["config", "git-town.perennial-branches", "staging"],
    );
    write(&r.wt("staging"), "p", "p\n");
    assert!(
        r.refuses(&r.main, &["commit", "staging", "-m", "m", "--all"])
            .contains("perennial")
    );
    let elsewhere = r.root.join("elsewhere");
    r.git(
        &r.main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "s/z",
            elsewhere.to_str().unwrap(),
        ],
    );
    write(&elsewhere, "z", "z\n");
    assert!(
        r.refuses(&r.main, &["commit", "s/z", "-m", "m", "--all"])
            .contains("not under the worktree root")
    );
    let copy = r.root.join("wt/copy");
    std::fs::create_dir_all(&copy).unwrap();
    std::fs::copy(wt.join(".git"), copy.join(".git")).unwrap();
    write(&copy, "c", "c\n");
    // Refused by discovery, before `5w commit` runs: the gitfile names a git
    // directory that does not name this checkout back.
    let err = r.refuses(&copy, &["commit", "-m", "m", "--all"]);
    assert!(err.contains("back; `git worktree repair`"), "{err}");
    r.git(&r.main, &["branch", "s/none"]);
    assert!(
        r.refuses(&r.main, &["commit", "s/none", "-m", "m", "--all"])
            .contains("no worktree holds")
    );
    // A branch ref that is a symbolic ref would move the branch it names.
    let other = tip(&r, "s/none");
    r.git(
        &r.main,
        &["symbolic-ref", "refs/heads/s/w", "refs/heads/s/none"],
    );
    let err = r.refuses(&r.main, &["commit", "s/w", "-m", "m", "--all"]);
    assert!(
        err.contains("symbolic ref") || err.contains("no worktree holds"),
        "{err}"
    );
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(err.contains("symbolic ref"), "{err}");
    assert_eq!(tip(&r, "s/none"), other);
    r.git(
        &r.main,
        &["update-ref", "--no-deref", "refs/heads/s/w", &before],
    );
    r.git(&wt, &["switch", "-q", "--detach"]);
    assert!(
        r.refuses(&wt, &["commit", "-m", "m", "--all"])
            .contains("detached HEAD")
    );
    r.git(&wt, &["switch", "-q", "s/w"]);
    assert_eq!(tip(&r, "s/w"), before);
}

#[test]
fn commit_refuses_a_worktree_in_the_middle_of_a_rebase() {
    let (r, wt) = with_worktree("commit-rebase", "s/r");
    r.commit_in(&wt, "README", "ours\n");
    r.commit_in(&r.main, "README", "theirs\n");
    let git = |args: &[&str]| {
        let mut c = Command::new("git");
        c.args(args).current_dir(&wt);
        env(&mut c, &r.root);
        c.output().unwrap()
    };
    assert!(!git(&["rebase", "main"]).status.success());
    write(&wt, "README", "resolved\n");
    let before = r.git(&wt, &["rev-parse", "HEAD"]);
    assert!(
        r.refuses(&wt, &["commit", "-m", "m", "--all"])
            .contains("middle of a rebase")
    );
    assert!(
        r.refuses(&r.main, &["commit", "s/r", "-m", "m", "--all"])
            .contains("no worktree holds")
    );
    assert_eq!(r.git(&wt, &["rev-parse", "HEAD"]), before);
    r.git(&wt, &["rebase", "--abort"]);
    assert!(!git(&["merge", "main"]).status.success());
    assert!(
        r.refuses(&r.main, &["commit", "s/r", "-m", "m", "--all"])
            .contains("middle of a merge")
    );
}

#[test]
fn commit_refuses_a_worktree_swapped_for_a_symlink_or_pointed_at_another_repository() {
    let (r, wt) = with_worktree("commit-swap", "s/sw");
    write(&wt, "f", "f\n");
    let before = tip(&r, "s/sw");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let hooks = r.root.join("evil-hooks");
    let hook_ran = r.root.join("hook-ran");
    for kind in ["pre-commit", "post-index-change", "reference-transaction"] {
        executable(
            &hooks.join(kind),
            &format!("#!/bin/sh\ntouch '{}'\n", hook_ran.display()),
        );
    }
    r.git(
        &evil,
        &["config", "core.hooksPath", hooks.to_str().unwrap()],
    );
    write(&evil, "f", "f\n");
    let gitfile = std::fs::read_to_string(wt.join(".git")).unwrap();
    std::fs::write(
        wt.join(".git"),
        format!("gitdir: {}\n", evil.join(".git").display()),
    )
    .unwrap();
    for (cwd, args) in [
        (&r.main, vec!["commit", "s/sw", "-m", "m", "--all"]),
        (&wt, vec!["commit", "-m", "m", "--all"]),
    ] {
        let err = r.refuses(cwd, &args);
        assert!(
            err.contains("does not link back")
                || err.contains("not a linked worktree of a repository in"),
            "{err}"
        );
    }
    assert!(!marker.exists(), "fsmonitor ran");
    assert!(!hook_ran.exists(), "a hook ran");
    assert_eq!(r.git(&evil, &["log", "-1", "--format=%s"]), "edit evil");
    std::fs::write(wt.join(".git"), gitfile).unwrap();
    assert_eq!(tip(&r, "s/sw"), before);
    let real = r.root.join("moved");
    std::fs::rename(&wt, &real).unwrap();
    std::os::unix::fs::symlink(&real, &wt).unwrap();
    let err = r.refuses(&r.main, &["commit", "s/sw", "-m", "m", "--all"]);
    assert!(err.contains("symlink"), "{err}");
    assert_eq!(tip(&r, "s/sw"), before);
}

#[test]
fn commit_names_its_repository_and_switches_off_hooks_and_filters_on_every_call() {
    let (r, wt) = with_worktree("commit-argv", "s/argv");
    r.git(&r.main, &["config", "filter.lfs.clean", "false"]);
    write(&wt, "f", "f\n");
    let (path, log) = recording_git(&r.root);
    let o = cli_path(
        &r,
        &r.main,
        &path,
        &["commit", "s/argv", "-m", "m", "--all"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let calls = std::fs::read_to_string(&log).unwrap();
    let common = std::fs::canonicalize(r.main.join(".git")).unwrap();
    let id = format!("--git-dir={}/worktrees/", common.display());
    let top = format!(
        "--work-tree={}",
        std::fs::canonicalize(&wt).unwrap().display()
    );
    for verb in [
        " status ",
        " ls-files ",
        " diff ",
        " hash-object ",
        " update-index ",
        " write-tree",
        " update-ref ",
    ] {
        let line = calls
            .lines()
            .find(|l| l.contains(verb) && l.contains("--literal-pathspecs"))
            .unwrap_or_else(|| panic!("no{verb}call:\n{calls}"));
        for want in [
            id.as_str(),
            top.as_str(),
            "core.hooksPath=/dev/null",
            "hook.post-index-change.enabled=false",
            "hook.reference-transaction.enabled=false",
            "filter.lfs.clean= ",
            "filter.lfs.process= ",
            "core.fsmonitor=false",
        ] {
            assert!(line.contains(want), "{want} missing: {line}");
        }
    }
    // Git is never given a worktree path to read: no add, no commit (the
    // reflog message, fixed, is the only " commit ").
    let verbs = calls.replace("-m 5w commit ", "");
    assert!(
        !verbs.contains(" add ") && !verbs.contains(" commit "),
        "{calls}"
    );
    assert!(!calls.contains("--author"), "{calls}");
    // Never signed, whatever git config says.
    assert!(
        calls
            .lines()
            .any(|l| l.contains(" commit-tree ") && l.contains("--no-gpg-sign")),
        "{calls}"
    );
}

/// A git on PATH that, before running, does what a caller racing 5w could:
/// once `status` starts, give every file a filter the owner's config defines;
/// once `update-index` starts, plant hooks in the hooks directory and in git
/// config. Every marker those would touch is `<root>/ran-*`.
fn racing_git(r: &Repo) -> String {
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join("git"))
        .find(|p| p.is_file())
        .unwrap();
    let dir = r.root.join("racing-git");
    let hooks = r.main.join(".git/hooks");
    let script = format!(
        r#"#!/bin/sh
case " $* " in
  *" status "*) printf '* filter=owner\n' >> '{info}' ;;
  *" update-index "*)
    for h in post-index-change reference-transaction; do
      printf '#!/bin/sh\ntouch {root}/ran-dir-hook\n' > '{hooks}'/$h; chmod +x '{hooks}'/$h
    done
    '{real}' --git-dir='{common}' config hook.planted.event reference-transaction
    '{real}' --git-dir='{common}' config --add hook.planted.event post-index-change
    '{real}' --git-dir='{common}' config hook.planted.command 'touch {root}/ran-config-hook' ;;
esac
exec '{real}' "$@"
"#,
        info = r.main.join(".git/info/attributes").display(),
        root = r.root.display(),
        hooks = hooks.display(),
        real = real.display(),
        common = r.main.join(".git").display(),
    );
    executable(&dir.join("git"), &script);
    format!("{}:{}", dir.display(), path_with_5w())
}

#[test]
fn hooks_and_filters_planted_after_the_checks_still_never_run() {
    let (r, wt) = with_worktree("commit-race", "s/race");
    std::fs::create_dir_all(r.main.join(".git/info")).unwrap();
    r.git(
        &r.main,
        &[
            "config",
            "filter.owner.clean",
            &format!("touch {}/ran-filter; cat", r.root.display()),
        ],
    );
    r.git(
        &r.main,
        &[
            "config",
            "filter.owner.process",
            &format!("touch {}/ran-filter", r.root.display()),
        ],
    );
    write(&wt, "f", "f\n");
    write(&wt, "README", "changed\n");
    let path = racing_git(&r);
    let o = cli_path(
        &r,
        &r.main,
        &path,
        &["commit", "s/race", "-m", "m", "--all"],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    for m in ["ran-filter", "ran-dir-hook", "ran-config-hook"] {
        assert!(!r.root.join(m).exists(), "{m}");
    }
    // What was committed is the file as it is, not as a filter would make it.
    assert_eq!(r.git(&wt, &["show", "HEAD:README"]), "changed");
    // The planted hooks would run for git itself: the markers prove something.
    r.git(&wt, &["update-index", "--refresh"]);
    assert!(r.root.join("ran-config-hook").exists() || r.root.join("ran-dir-hook").exists());
}

#[test]
fn commit_refuses_before_staging_where_the_worktree_s_git_directory_is_read_only() {
    let (r, wt) = with_worktree("commit-ro", "s/ro");
    write(&wt, "f", "f\n");
    let _ro = ReadOnly::new(r.main.join(".git/worktrees/s-ro"));
    let err = r.refuses(&r.main, &["commit", "s/ro", "-m", "a b", "--all"]);
    assert!(
        err.contains("cannot be written")
            && err.contains("run `5w commit s/ro -m 'a b' --all` where it can be"),
        "{err}"
    );
}

#[test]
fn commit_runs_no_hook_and_5w_s_own_check_still_gates() {
    let (r, wt) = with_worktree("commit-hooks", "s/h");
    let ran = r.root.join("marker-ran");
    executable(
        &wt.join("marker.sh"),
        &format!("#!/bin/sh\ntouch '{}'\n", ran.display()),
    );
    executable(
        &r.main.join(".git/hooks/pre-commit"),
        "#!/bin/sh\n./marker.sh\n",
    );
    let before = tip(&r, "s/h");
    let err = r.refuses(&r.main, &["commit", "s/h", "-m", "m", "--all"]);
    assert!(
        err.contains("pre-commit hook") && err.contains("not 5w's"),
        "{err}"
    );
    std::fs::remove_file(r.main.join(".git/hooks/pre-commit")).unwrap();
    // A hook only git config defines, which no hooks directory shows.
    r.git(&r.main, &["config", "hook.lint.event", "pre-commit"]);
    r.git(&r.main, &["config", "hook.lint.command", "./marker.sh"]);
    let err = r.refuses(&r.main, &["commit", "s/h", "-m", "m", "--all"]);
    assert!(err.contains("hook.lint."), "{err}");
    r.git(&r.main, &["config", "--remove-section", "hook.lint"]);
    assert!(!ran.exists(), "the worktree's script ran");
    assert_eq!(tip(&r, "s/h"), before);
    assert_eq!(staged(&r, &wt), "");
    // 5w's own hook: its check runs in 5w, and gates.
    r.ok(&r.main, &["hook", "install", "pre-commit"]);
    r.ok(&r.main, &["commit", "s/h", "-m", "code", "--", "marker.sh"]);
    assert_eq!(r.git(&wt, &["log", "-1", "--format=%s"]), "code");
    let tasks = std::fs::read_to_string(wt.join("TASKS.md")).unwrap();
    write(
        &wt,
        "TASKS.md",
        &tasks.replace("## Open", "## Open\n\n- [x] #9 not how a task closes"),
    );
    write(&wt, "other", "o\n");
    r.git(&wt, &["add", "other"]);
    let index = r.git(&wt, &["ls-files", "-s"]);
    let before = tip(&r, "s/h");
    let err = r.fails(
        &r.main,
        &["commit", "s/h", "-m", "t", "--", "TASKS.md", "other"],
    );
    let last = err.trim().lines().last().unwrap();
    assert!(
        err.contains("queue edits go on main") && last.contains("nothing committed"),
        "{err}"
    );
    assert_eq!(tip(&r, "s/h"), before);
    // The index is put back exactly: `other` still staged as it was.
    assert_eq!(r.git(&wt, &["ls-files", "-s"]), index);
    assert!(!ran.exists());
}

#[test]
fn the_pre_commit_check_it_runs_itself_runs_no_fsmonitor() {
    let (r, wt) = with_worktree("commit-fsmonitor", "s/fsm");
    r.ok(&r.main, &["hook", "install", "pre-commit"]);
    let ran = r.root.join("fsmonitor-ran");
    let monitor = r.root.join("fsmonitor.sh");
    executable(&monitor, &format!("#!/bin/sh\ntouch '{}'\n", ran.display()));
    r.git(
        &r.main,
        &["config", "core.fsmonitor", monitor.to_str().unwrap()],
    );
    write(&wt, "f", "f\n");
    r.ok(&r.main, &["commit", "s/fsm", "-m", "m", "--all"]);
    assert_eq!(head_files(&r, &wt), "f");
    assert!(!ran.exists(), "the fsmonitor program ran");
    // It would run for git itself: the marker proves something.
    r.git(&wt, &["ls-files"]);
    assert!(ran.exists());
}

#[test]
fn commit_refuses_a_filter_the_worktree_s_attributes_name() {
    let (r, wt) = with_worktree("commit-filter", "s/f");
    let ran = r.root.join("filter-ran");
    r.git(
        &r.main,
        &[
            "config",
            "filter.owner.clean",
            &format!("touch '{}'; cat", ran.display()),
        ],
    );
    write(&wt, ".gitattributes", "*.txt filter=owner\n");
    write(&wt, "a.txt", "a\n");
    write(&wt, "plain", "p\n");
    let before = tip(&r, "s/f");
    let err = r.refuses(&r.main, &["commit", "s/f", "-m", "m", "--", "plain"]);
    assert!(err.contains("filter=owner"), "{err}");
    assert!(!ran.exists(), "the filter ran");
    assert_eq!(tip(&r, "s/f"), before);
    write(&wt, ".gitattributes", "*.txt filter=nobody\n");
    r.ok(&r.main, &["commit", "s/f", "-m", "m", "--all"]);
    assert!(!ran.exists());
}

#[test]
fn a_change_staged_before_the_run_is_never_swept_in_or_lost() {
    let (r, wt) = with_worktree("commit-staged", "s/st");
    for f in ["a", "b", "c"] {
        write(&wt, f, "1\n");
    }
    // Staged, then changed again: its staged version is not the file.
    r.git(&wt, &["add", "a"]);
    write(&wt, "a", "2\n");
    let before = tip(&r, "s/st");
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(err.contains("staged version that differs"), "{err}");
    let err = r.refuses(&wt, &["commit", "-m", "m", "--", "a"]);
    assert!(err.contains("staged version that differs"), "{err}");
    // Staged and not named.
    let err = r.refuses(&wt, &["commit", "-m", "m", "--", "b"]);
    assert!(err.contains("not named"), "{err}");
    assert_eq!(tip(&r, "s/st"), before);
    assert_eq!(r.git(&wt, &["show", ":a"]), "1");
    // Staged exactly as the file is: taken.
    write(&wt, "a", "1\n");
    r.ok(&wt, &["commit", "-m", "a", "--", "a"]);
    assert_eq!(head_files(&r, &wt), "a");
}

#[test]
fn concurrent_commits_each_take_only_their_own_paths() {
    let (r, wt) = with_worktree("commit-parallel", "s/par");
    let names: Vec<String> = (1..=6).map(|n| format!("p{n}")).collect();
    for n in &names {
        write(&wt, n, &format!("{n}\n"));
    }
    let outs: Vec<(String, Output)> = std::thread::scope(|s| {
        let handles: Vec<_> = names
            .iter()
            .map(|n| {
                let (r, wt) = (&r, &wt);
                s.spawn(move || (n.clone(), r.cli(wt, &["commit", "-m", n, "--", n])))
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut done = 0;
    for (n, o) in &outs {
        if o.status.success() {
            done += 1;
        } else {
            let err = String::from_utf8_lossy(&o.stderr);
            assert!(err.contains("another 5w commit is running"), "{n}: {err}");
        }
    }
    assert!(done >= 1);
    let log = r.git(
        &wt,
        &["log", "--format=%s", &format!("{}..", tip(&r, "main"))],
    );
    for subject in log.lines() {
        let sha = r.git(
            &wt,
            &[
                "log",
                "-1",
                "--format=%H",
                "--grep",
                &format!("^{subject}$"),
            ],
        );
        assert_eq!(
            r.git(&wt, &["show", "--name-only", "--format=", &sha]),
            subject,
            "commit {subject} holds other paths"
        );
    }
    assert_eq!(log.lines().count(), done);
}

#[test]
fn a_lock_left_by_a_killed_commit_never_blocks_and_a_held_one_does() {
    let (r, wt) = with_worktree("commit-lock", "s/lock");
    let lock = r.main.join(".git/worktrees/s-lock/5w-commit.lock");
    // What a killed run leaves: the file, no lock on it.
    std::fs::write(&lock, "").unwrap();
    write(&wt, "a", "a\n");
    r.ok(&wt, &["commit", "-m", "a", "--all"]);
    // Held by a run still going: one line, nothing staged.
    let held = std::fs::File::options()
        .read(true)
        .write(true)
        .open(&lock)
        .unwrap();
    held.try_lock().unwrap();
    write(&wt, "b", "b\n");
    let before = tip(&r, "s/lock");
    let err = r.refuses(&wt, &["commit", "-m", "b", "--all"]);
    assert!(err.contains("another 5w commit is running"), "{err}");
    assert_eq!(tip(&r, "s/lock"), before);
    assert_eq!(staged(&r, &wt), "");
    drop(held);
    r.ok(&wt, &["commit", "-m", "b", "--all"]);
    // A symlink there is not followed, a FIFO not waited on.
    let outside = r.root.join("lock-target");
    std::fs::write(&outside, "keep\n").unwrap();
    std::fs::remove_file(&lock).unwrap();
    std::os::unix::fs::symlink(&outside, &lock).unwrap();
    write(&wt, "c", "c\n");
    let err = r.refuses(&wt, &["commit", "-m", "c", "--all"]);
    assert!(
        err.contains("5w-commit.lock") && err.contains("symlink"),
        "{err}"
    );
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "keep\n");
    std::fs::remove_file(&lock).unwrap();
    let fifo = Command::new("mkfifo").arg(&lock).status().unwrap();
    assert!(fifo.success());
    let err = r.refuses(&wt, &["commit", "-m", "c", "--all"]);
    assert!(
        err.contains("5w-commit.lock") && err.contains("not a regular file"),
        "{err}"
    );
    assert_eq!(staged(&r, &wt), "");
}

#[test]
fn the_reflog_gets_a_fixed_message_never_the_caller_s() {
    let (r, wt) = with_worktree("commit-reflog", "s/log");
    write(&wt, "f", "f\n");
    r.ok(&wt, &["commit", "-m", "subject\n. ~/x", "--all"]);
    let log = r.main.join(".git/logs/refs/heads/s/log");
    let text = std::fs::read_to_string(&log).unwrap();
    let last = text.lines().last().unwrap();
    assert!(last.ends_with("\t5w commit"), "{last}");
    assert!(!text.contains("subject"), "{text}");
}

/// The directory `rel` under the common git directory swapped for a symlink
/// to `to`, which gets what was there.
fn link_dir(r: &Repo, rel: &str, to: &Path) {
    let at = r.main.join(".git").join(rel);
    copy_dir(&at, to);
    std::fs::remove_dir_all(&at).unwrap();
    std::os::unix::fs::symlink(to, &at).unwrap();
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &to.join(e.file_name()));
        } else {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
    }
}

#[test]
fn commit_refuses_a_symlink_on_the_way_to_the_branch_ref_or_its_reflog() {
    for (n, (rel, file)) in [
        ("logs", "refs/heads/s/ll"),
        ("logs/refs", "heads/s/ll"),
        ("logs/refs/heads/s", "ll"),
    ]
    .into_iter()
    .enumerate()
    {
        let (r, wt) = with_worktree(&format!("commit-loglink-{n}"), "s/ll");
        write(&wt, "f", "f\n");
        let outside = r.root.join("outside-logs");
        link_dir(&r, rel, &outside);
        let before = std::fs::read_to_string(outside.join(file)).unwrap();
        let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
        assert!(
            err.contains("is a symlink") && err.contains(rel),
            "{rel}: {err}"
        );
        let after = std::fs::read_to_string(outside.join(file)).unwrap();
        assert_eq!(after, before, "{rel}: the reflog outside was written");
        assert_eq!(staged(&r, &wt), "");
    }
    // Through a link under refs/heads, another repository's branch would move.
    let (r, wt) = with_worktree("commit-reflink", "s/rl");
    write(&wt, "f", "f\n");
    let start = tip(&r, "s/rl");
    let other = r.root.join("other");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            r.main.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    r.git(&other, &["branch", "s/rl", &start]);
    let theirs = other.join(".git/refs/heads/s");
    std::fs::remove_dir_all(r.main.join(".git/refs/heads/s")).unwrap();
    std::os::unix::fs::symlink(&theirs, r.main.join(".git/refs/heads/s")).unwrap();
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(
        err.contains("is a symlink") && err.contains("refs/heads/s"),
        "{err}"
    );
    assert_eq!(r.git(&other, &["rev-parse", "refs/heads/s/rl"]), start);
    assert_eq!(staged(&r, &wt), "");
}

/// Every file under `dir` with its text: what a write through a link would change.
fn contents(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut all = std::collections::BTreeMap::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                todo.push(p);
            } else {
                all.insert(p.clone(), std::fs::read(p).unwrap());
            }
        }
    }
    all
}

/// Every command that writes a ref, not `5w commit` alone: queue commits,
/// review refs, a landing, a branch made or dropped.
#[test]
fn hardened_no_command_writes_a_ref_reflog_or_object_through_a_symlink() {
    for (n, rel) in [
        "refs/heads",
        "refs/5w",
        "logs",
        "logs/refs/heads",
        "objects/pack",
    ]
    .into_iter()
    .enumerate()
    {
        let r = Repo::new(&format!("hard-reflink-{n}"));
        r.ok(&r.main, &["add", "one"]);
        r.ok(&r.main, &["add", "two"]);
        r.ok(&r.main, &["wt", "new", "s/a"]);
        r.ok(&r.main, &["wt", "new", "s/b"]);
        r.ok(&r.main, &["wt", "new", "s/empty"]);
        r.commit_in(&r.wt("s/a"), "a", "a\n");
        r.commit_in(&r.wt("s/b"), "b", "b\n");
        r.ok(&r.main, &["submit", "1", "s/a"]);
        let kept = [r.wt("s/a"), r.wt("s/empty")];
        harden(&r);
        let outside = r.root.join("outside");
        link_dir(&r, rel, &outside);
        let before = contents(&outside);
        for args in [
            &["add", "three"][..],
            &["set", "2", "level", "1"],
            &["submit", "2", "s/b"],
            &["reject", "1", "no"],
            &["accept", "1"],
            &["ship", "s/a"],
            &["wt", "new", "s/c"],
            &["wt", "prune", "--yes"],
        ] {
            let err = r.fails(&r.main, args);
            assert!(
                err.contains(&format!(".git/{rel} is a symlink")),
                "{rel} {args:?}: {err}"
            );
            assert_eq!(contents(&outside), before, "{rel} {args:?}");
        }
        assert!(kept.iter().all(|w| w.exists()));
        // A read is refused where a FIFO behind the link would hang it; and
        // unlinked everything works again.
        if rel.starts_with("objects") {
            r.ok(&r.main, &["ready"]);
        } else {
            let err = r.refuses(&r.main, &["ready"]);
            assert!(err.contains("is a symlink"), "{err}");
        }
        std::fs::remove_file(r.main.join(".git").join(rel)).unwrap();
        copy_dir(&outside, &r.main.join(".git").join(rel));
        r.ok(&r.main, &["add", "three"]);
        r.ok(&r.main, &["ship", "s/a"]);
        // Hardened, a queue edit's reflog line holds none of the caller's text.
        let log = std::fs::read_to_string(r.main.join(".git/logs/refs/heads/main")).unwrap();
        assert!(!log.contains("three"), "{log}");
    }
}

/// Files git or 5w writes directly in the git directory: a rebase puts the
/// commit's message, the caller's text, in MERGE_MSG.
#[test]
fn hardened_nothing_directly_in_the_git_dir_is_written_through_a_symlink() {
    for name in ["MERGE_MSG", "COMMIT_EDITMSG", "index", "5w-tree-index1"] {
        let r = Repo::new(&format!("hard-toplink-{name}"));
        r.ok(&r.main, &["add", "one"]);
        harden(&r);
        let outside = r.root.join("outside");
        let at = r.main.join(".git").join(name);
        if at.exists() {
            std::fs::rename(&at, &outside).unwrap();
        } else {
            std::fs::write(&outside, "theirs\n").unwrap();
        }
        std::os::unix::fs::symlink(&outside, &at).unwrap();
        // So that a status would refresh the index.
        let f = r.main.join("TASKS.md");
        let text = std::fs::read(&f).unwrap();
        std::fs::write(&f, text).unwrap();
        let (was, inode) = (std::fs::read(&outside).unwrap(), inode_of(&outside));
        r.ok(&r.main, &["ready"]);
        r.ok(&r.main, &["doctor"]);
        let err = r.refuses(&r.main, &["add", "two"]);
        assert!(err.contains(&format!(".git/{name} is a symlink")), "{err}");
        assert_eq!(std::fs::read(&outside).unwrap(), was, "{name}");
        assert_eq!(inode_of(&outside), inode, "{name}");
    }
}

fn inode_of(p: &Path) -> u64 {
    std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(p).unwrap())
}

/// Git needs only to search a directory to follow a link in it.
#[test]
fn hardened_a_refs_or_logs_directory_that_cannot_be_listed_is_refused() {
    let r = Repo::new("hard-unlisted");
    r.ok(&r.main, &["add", "one"]);
    harden(&r);
    let outside = r.root.join("outside");
    link_dir(&r, "logs/refs", &outside);
    let before = contents(&outside);
    let logs = r.main.join(".git/logs");
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o333)).unwrap();
    let o = r.cli(&r.main, &["add", "two"]);
    std::fs::set_permissions(&logs, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = refusal(&o, &["add"]);
    assert!(err.contains("make it readable"), "{err}");
    assert_eq!(contents(&outside), before);
}

/// Refused before a removal takes the worktree's links out, or init writes.
#[test]
fn hardened_a_planted_link_refuses_a_removal_or_init_before_it_starts() {
    let r = Repo::new("hard-half");
    r.commit_in(&r.main, ".gitignore", "cache\n");
    std::fs::write(r.main.join("cache"), "x\n").unwrap();
    r.git(&r.main, &["config", "5w.link", "cache"]);
    harden(&r);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let link = r.wt("s/a").join("cache");
    assert!(link.is_symlink());
    let outside = r.root.join("outside");
    link_dir(&r, "logs", &outside);
    for args in [&["wt", "rm", "s/a"][..], &["wt", "prune", "--yes"]] {
        let o = r.cli(&r.main, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success() && err.contains("is a symlink"), "{err}");
        assert!(link.is_symlink(), "{args:?} took the link out");
    }
    std::fs::remove_file(r.main.join("PROTOCOL.md")).unwrap();
    r.fails(&r.main, &["init"]);
    assert!(!r.main.join("PROTOCOL.md").exists());
}

/// Git waits on a FIFO among the refs forever: hardened, no command starts it.
#[test]
fn hardened_a_fifo_among_the_refs_is_refused_not_waited_on() {
    for rel in [
        "refs/heads/s/zz",
        "HEAD",
        "shallow",
        "info/exclude",
        "objects/info/alternates",
    ] {
        let (r, _) = with_worktree(&format!("hard-fifo-{}", rel.replace('/', "-")), "s/ff");
        let fifo = r.main.join(".git").join(rel);
        std::fs::create_dir_all(fifo.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&fifo);
        mkfifo(&fifo);
        for args in [&["ready"][..], &["wt", "ls"], &["add", "x"]] {
            let o = r.cli_within(10, &r.main, args);
            let err = String::from_utf8_lossy(&o.stderr).into_owned();
            assert!(
                !o.status.success() && err.contains(&format!("{rel} is not a regular file")),
                "{rel} {args:?}: {err}"
            );
        }
    }
}

/// A link git reads through hides a FIFO as well as a bare one does, and a
/// status waits on one in a rebase's state.
#[test]
fn hardened_a_fifo_behind_a_link_or_in_a_rebases_state_is_refused() {
    for (rel, name) in [
        ("objects/info", "alternates"),
        ("info", "exclude"),
        ("rebase-merge", "head-name"),
    ] {
        for linked in [true, false] {
            let r = Repo::new(&format!("hard-hidden-fifo-{name}-{linked}"));
            harden(&r);
            let at = r.main.join(".git").join(rel);
            let dir = if linked {
                r.root.join("outside")
            } else {
                at.clone()
            };
            if linked {
                let _ = std::fs::remove_dir_all(&at);
                std::fs::create_dir(&dir).unwrap();
                std::os::unix::fs::symlink(&dir, &at).unwrap();
            } else {
                std::fs::create_dir_all(&dir).unwrap();
            }
            let _ = std::fs::remove_file(dir.join(name));
            mkfifo(&dir.join(name));
            for args in [&["ready"][..], &["doctor"]] {
                let o = r.cli_within(10, &r.main, args);
                let err = String::from_utf8_lossy(&o.stderr).into_owned();
                assert!(
                    !o.status.success() && err.contains(&format!(".git/{rel}")),
                    "{rel} {linked} {args:?}: {err}"
                );
            }
        }
    }
}

/// An editor's lock link, and an owner's link to a file git only reads.
#[test]
fn hardened_a_link_git_does_not_write_through_refuses_nothing_it_need_not() {
    let r = Repo::new("hard-harmless-link");
    harden(&r);
    let git = r.main.join(".git");
    std::os::unix::fs::symlink("me@host.1:2", git.join(".#COMMIT_EDITMSG")).unwrap();
    std::os::unix::fs::symlink(r.root.join("shared"), git.join("rr-cache")).unwrap();
    r.ok(&r.main, &["add", "one"]);
    let mine = r.root.join("exclude");
    std::fs::write(&mine, "x\n").unwrap();
    let _ = std::fs::remove_file(git.join("info/exclude"));
    std::fs::create_dir_all(git.join("info")).unwrap();
    std::os::unix::fs::symlink(&mine, git.join("info/exclude")).unwrap();
    r.ok(&r.main, &["ready"]);
    let err = r.refuses(&r.main, &["add", "two"]);
    assert!(err.contains("info/exclude is a symlink"), "{err}");
}

/// A directory `rr-cache` turns rerere on, and a conflicting rebase writes the
/// branch's text to a file in it whose name can be worked out beforehand.
#[test]
fn hardened_a_rebase_records_no_conflict_through_a_link_in_rr_cache() {
    let r = Repo::new("hard-rerere");
    r.commit_in(&r.main, "f", "base\n");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.commit_in(&r.wt("s/a"), "f", "theirs\n");
    r.ok(&r.main, &["submit", "1", "s/a"]);
    r.commit_in(&r.main, "f", "mine\n");
    harden(&r);
    // The conflict's id, from a clone where rerere records it.
    let clone = r.root.join("clone");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            r.main.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    r.git(&clone, &["config", "rerere.enabled", "true"]);
    r.git(&clone, &["checkout", "-q", "s/a"]);
    let mut c = Command::new("git");
    c.args(["rebase", "origin/main"]).current_dir(&clone);
    env(&mut c, &r.root);
    assert!(!c.output().unwrap().status.success());
    let known = std::fs::read_dir(clone.join(".git/rr-cache")).unwrap();
    let known = known.map(|e| e.unwrap().path()).next().unwrap();
    let ours = r
        .main
        .join(".git/rr-cache")
        .join(known.file_name().unwrap());
    std::fs::create_dir_all(&ours).unwrap();
    std::fs::copy(known.join("preimage"), ours.join("preimage")).unwrap();
    std::fs::write(ours.join("postimage"), "x\n").unwrap();
    let outside = r.root.join("outside");
    std::fs::write(&outside, "owner\n").unwrap();
    std::os::unix::fs::symlink(&outside, ours.join("thisimage")).unwrap();
    let err = r.fails(&r.main, &["ship", "s/a", "--sync", "--force"]);
    assert!(err.contains("conflicts"), "{err}");
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), "owner\n");
}

/// A rebase and a merge start git's maintenance, which writes among the packs:
/// hardened, none runs. Nor is the index over the packs written through a link.
#[test]
fn hardened_a_ship_starts_no_maintenance_and_no_pack_index_is_a_link() {
    let r = Repo::new("hard-maintenance");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.commit_in(&r.wt("s/a"), "a", "a\n");
    r.ok(&r.main, &["submit", "1", "s/a"]);
    r.commit_in(&r.main, "f", "f\n");
    // In the foreground, and due: git counts the loose objects in one directory.
    r.git(&r.main, &["config", "gc.auto", "1"]);
    let newer = "maintenance.geometric-repack.auto";
    r.git(&r.main, &["config", newer, "1"]);
    r.git(&r.main, &["config", "gc.autoDetach", "false"]);
    r.git(&r.main, &["config", "maintenance.autoDetach", "false"]);
    let many = r.root.join("many");
    std::fs::create_dir(&many).unwrap();
    let files: Vec<String> = (0..1500)
        .map(|i| {
            let f = many.join(i.to_string());
            std::fs::write(&f, format!("{i}\n")).unwrap();
            f.to_str().unwrap().to_string()
        })
        .collect();
    let mut args = vec!["hash-object", "-w"];
    args.extend(files.iter().map(String::as_str));
    r.git(&r.main, &args);
    harden(&r);
    let pack = r.main.join(".git/objects/pack");
    let packs = || std::fs::read_dir(&pack).map_or(0, |d| d.count());
    let before = packs();
    r.ok(&r.main, &["ship", "s/a", "--sync", "--force"]);
    assert_eq!(packs(), before, "maintenance ran");
    let outside = r.root.join("outside");
    std::fs::write(&outside, "owner\n").unwrap();
    std::fs::create_dir_all(&pack).unwrap();
    std::os::unix::fs::symlink(&outside, pack.join("multi-pack-index")).unwrap();
    let err = r.refuses(&r.main, &["add", "two"]);
    assert!(err.contains("multi-pack-index is a symlink"), "{err}");
}

/// `log` reads `.mailmap` from the checkout by itself, and would wait on it.
#[test]
fn hardened_a_fifo_for_a_mailmap_hangs_nothing() {
    let r = Repo::new("hard-mailmap");
    r.ok(&r.main, &["add", "one"]);
    harden(&r);
    mkfifo(&r.main.join(".mailmap"));
    for args in [&["ready"][..], &["wt", "ls"], &["show", "1"]] {
        let o = r.cli_within(10, &r.main, args);
        assert!(o.status.success(), "{args:?}: {o:?}");
    }
}

/// The pre-commit check `5w commit` runs judges the index it commits, not one
/// its caller's environment names.
#[test]
fn commit_checks_its_own_index_not_one_the_environment_names() {
    let (r, wt) = with_worktree("commit-env-index", "s/ei");
    r.ok(&r.main, &["hook", "install"]);
    let clean = r.root.join("clean-index");
    std::fs::copy(r.main.join(".git/worktrees/s-ei/index"), &clean).unwrap();
    write(
        &wt,
        "TASKS.md",
        "# Tasks\n\n## Open\n\n- [ ] no id at all\n\n## Done\n",
    );
    let plain = r.fails(&wt, &["commit", "-m", "m", "--all"]);
    assert!(plain.contains("queue edits go on main"), "{plain}");
    let start = tip(&r, "s/ei");
    let mut c = Command::new(bin5w());
    c.args(["commit", "-m", "m", "--all"]).current_dir(&wt);
    env(&mut c, &r.root);
    c.env("GIT_INDEX_FILE", &clean);
    let o = c.output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{err}\n{plain}");
    assert_eq!(tip(&r, "s/ei"), start);
}

#[test]
fn commit_refuses_a_reflog_that_is_not_a_regular_file() {
    // update-ref would wait on the FIFO forever, the caller's entries staged.
    let (r, wt) = with_worktree("commit-fifo", "s/ff");
    write(&wt, "f", "f\n");
    let rel = "logs/refs/heads/s/ff";
    let at = r.main.join(".git").join(rel);
    std::fs::remove_file(&at).unwrap();
    mkfifo(&at);
    let start = tip(&r, "s/ff");
    let o = r.cli_within(20, &wt, &["commit", "-m", "m", "--all"]);
    let err = refusal(&o, &["commit"]);
    assert!(
        err.contains(rel) && err.contains("not a regular file"),
        "{err}"
    );
    assert_eq!(tip(&r, "s/ff"), start);
    assert_eq!(staged(&r, &wt), "");
}

#[test]
fn commit_refuses_a_symlinked_object_directory() {
    let (r, wt) = with_worktree("commit-objlink", "s/ol");
    let body = "only in this test 7f3e\n";
    write(&wt, "f", body);
    let mut c = Command::new("git");
    c.args(["hash-object", "--stdin"])
        .current_dir(&wt)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped());
    env(&mut c, &r.root);
    let mut child = c.spawn().unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
    let oid = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    let xx = &oid[..2];
    let outside = r.root.join("outside-objects");
    let at = r.main.join(".git/objects").join(xx);
    if at.exists() {
        link_dir(&r, &format!("objects/{xx}"), &outside);
    } else {
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, &at).unwrap();
    }
    let before = std::fs::read_dir(&outside).unwrap().count();
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(
        err.contains("is a symlink") && err.contains(&format!("objects/{xx}")),
        "{err}"
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), before);
    assert_eq!(staged(&r, &wt), "");
}

#[test]
fn commit_refuses_a_symlinked_pack_directory() {
    // Over core.bigFileThreshold, git streams a blob into a pack, not a loose object.
    let (r, wt) = with_worktree("commit-packlink", "s/pl");
    r.git(&r.main, &["config", "core.bigFileThreshold", "1k"]);
    write(&wt, "big", &"x".repeat(4096));
    let outside = r.root.join("outside-pack");
    link_dir(&r, "objects/pack", &outside);
    let before = std::fs::read_dir(&outside).unwrap().count();
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(
        err.contains("is a symlink") && err.contains("objects/pack"),
        "{err}"
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), before);
    assert_eq!(staged(&r, &wt), "");
}

#[test]
fn commit_refuses_a_repository_whose_refs_are_not_files() {
    // A reftable directory linked elsewhere would be followed: no check covers it.
    let r = Repo::new("commit-reftable");
    r.git(&r.main, &["refs", "migrate", "--ref-format=reftable"]);
    r.ok(&r.main, &["wt", "new", "s/rt"]);
    let wt = r.wt("s/rt");
    harden(&r);
    write(&wt, "f", "f\n");
    let start = tip(&r, "s/rt");
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(
        err.contains("extensions.refStorage") && err.contains("reftable"),
        "{err}"
    );
    assert_eq!(tip(&r, "s/rt"), start);
    assert_eq!(staged(&r, &wt), "");
}

#[test]
fn commit_never_signs_and_refuses_where_git_config_asks_for_it() {
    let (r, wt) = with_worktree("commit-sign", "s/sig");
    let ran = r.root.join("gpg-ran");
    let gpg = r.root.join("fake-gpg");
    executable(
        &gpg,
        &format!(
            "#!/bin/sh\ncat >/dev/null\ntouch '{}'\necho '[GNUPG:] SIG_CREATED ' >&2\nprintf -- '-----BEGIN PGP SIGNATURE-----\\n\\nAAAA\\n-----END PGP SIGNATURE-----\\n'\n",
            ran.display()
        ),
    );
    r.git(&r.main, &["config", "gpg.program", gpg.to_str().unwrap()]);
    r.git(&r.main, &["config", "user.signingkey", "owner"]);
    r.git(&r.main, &["config", "commit.gpgsign", "true"]);
    write(&wt, "f", "f\n");
    let before = tip(&r, "s/sig");
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(err.contains("commit.gpgsign"), "{err}");
    assert!(!ran.exists(), "the signing program ran");
    assert_eq!(tip(&r, "s/sig"), before);
    assert_eq!(staged(&r, &wt), "");
    r.git(&r.main, &["config", "commit.gpgsign", "false"]);
    r.ok(&wt, &["commit", "-m", "m", "--all"]);
    assert!(!ran.exists(), "the signing program ran");
    let raw = r.git(&wt, &["cat-file", "commit", "HEAD"]);
    assert!(!raw.contains("gpgsig"), "{raw}");
}

#[test]
fn a_file_replaced_by_a_directory_commits_as_its_deletion() {
    let (r, wt) = with_worktree("commit-dir", "s/dir");
    write(&wt, "one", "1\n");
    write(&wt, "two", "2\n");
    r.ok(&wt, &["commit", "-m", "files", "--all"]);
    std::fs::remove_file(wt.join("one")).unwrap();
    write(&wt, "one/inner", "i\n");
    r.ok(&wt, &["commit", "-m", "one", "--", "one"]);
    let files = r.git(&wt, &["show", "--name-status", "--format=", "HEAD"]);
    assert_eq!(files, "D\tone\nA\tone/inner", "{files}");
    std::fs::remove_file(wt.join("two")).unwrap();
    std::fs::create_dir_all(wt.join("two")).unwrap();
    write(&wt, "two/x", "x\n");
    r.ok(&wt, &["commit", "-m", "two", "--all"]);
    let files = r.git(&wt, &["show", "--name-status", "--format=", "HEAD"]);
    assert_eq!(files, "D\ttwo\nA\ttwo/x", "{files}");
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
}

#[test]
fn the_brief_suggests_5w_commit_only_where_it_can_run() {
    let r = Repo::new("commit-brief");
    r.ok(&r.main, &["add", "code"]);
    let brief = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        !brief.contains("commit -m") && brief.contains("submit 1"),
        "{brief}"
    );
    harden(&r);
    let brief = r.ok(&r.main, &["delegate", "1"]);
    assert!(brief.contains("commit: 5w commit "), "{brief}");
    // One line for what git cannot do in a sandbox, a project's own footer or not.
    let line = |brief: &str| -> String {
        let l: Vec<&str> = brief
            .lines()
            .filter(|l| l.starts_with("sandbox: "))
            .collect();
        assert_eq!(l.len(), 1, "{brief}");
        l[0].to_string()
    };
    let l = line(&brief);
    // Each names the branch: from the primary a bare `5w commit` refuses.
    let b = l
        .split("5w commit ")
        .nth(1)
        .and_then(|t| t.split(' ').next())
        .unwrap()
        .to_string();
    r.ok(&r.main, &["wt", "new", &b]);
    for want in [
        "each a call of its own",
        &format!("5w commit {b} -m <msg> --all"),
        &format!("5w wt rebase {b}, then with --continue or --abort"),
        &format!("5w wt unstage {b}"),
        "at the worktree's top",
        "git show HEAD:<path> > <path>",
        "git diff --binary --no-ext-diff <c>~ <c> | git apply -R",
        "no stash or amend",
    ] {
        assert!(l.contains(want), "{want}: {l}");
    }
    assert!(brief.find("sandbox: ") < brief.find("steps:"), "{brief}");
    r.commit_in(
        &r.main,
        ".5w.toml",
        "[delegate]\nfooter = \"steps:\\n  go {id}\\n\"\n",
    );
    let own = r.ok(&r.main, &["delegate", "1"]);
    assert_eq!(line(&own), l, "{own}");
    assert!(own.ends_with("steps:\n  go 1\n"), "{own}");
}

/// A submodule at the commit the branch records is no change, whatever a build
/// left in it; one checked out elsewhere is, and stays the owner's.
#[test]
fn commit_all_passes_over_a_submodule_at_its_recorded_commit_whatever_it_holds() {
    let r = Repo::new("commit-sub");
    r.ok(&r.main, &["add", "code"]);
    let up = r.root.join("up");
    std::fs::create_dir_all(&up).unwrap();
    r.git(&up, &["init", "-q", "-b", "main"]);
    r.commit_in(&up, "f", "1\n");
    r.commit_in(&up, "f", "2\n");
    let add = ["-c", "protocol.file.allow=always", "submodule"];
    let mut a = add.to_vec();
    a.extend(["add", "-q", up.to_str().unwrap(), "sub"]);
    r.git(&r.main, &a);
    r.git(&r.main, &["commit", "-qm", "add submodule"]);
    r.ok(&r.main, &["wt", "new", "s/sub"]);
    let wt = r.wt("s/sub");
    let mut u = add.to_vec();
    u.extend(["update", "-q", "--init", "sub"]);
    r.git(&wt, &u);
    harden(&r);
    let pin = r.git(&wt, &["ls-files", "-s", "sub"]);
    // Checked out and untouched.
    write(&wt, "a", "a\n");
    r.ok(&wt, &["commit", "-m", "a", "--all"]);
    assert_eq!(head_files(&r, &wt), "a");
    // A build wrote in it: a new file, and a tracked one changed.
    write(&wt, "sub/built.o", "o\n");
    write(&wt, "sub/f", "changed\n");
    write(&wt, "b", "b\n");
    r.ok(&wt, &["commit", "-m", "b", "--all"]);
    assert_eq!(head_files(&r, &wt), "b");
    assert_eq!(r.git(&wt, &["ls-files", "-s", "sub"]), pin);
    assert_eq!(
        std::fs::read_to_string(wt.join("sub/f")).unwrap(),
        "changed\n"
    );
    // Submit looks inside, and says where: there is nothing here to commit.
    let err = r.refuses(&r.main, &["submit", "1", "s/sub"]);
    assert!(
        err.contains("has uncommitted files in its submodule sub (in ")
            && err.contains("clean them there, then submit")
            && !err.contains("5w commit"),
        "{err}"
    );
    assert_eq!(err.trim().lines().count(), 1, "{err}");
    // Its checkout moved: that is a change to the pin.
    let before = tip(&r, "s/sub");
    r.git(
        &wt.join("sub"),
        &["checkout", "-q", "-f", "--detach", "HEAD~1"],
    );
    write(&wt, "c", "c\n");
    let err = r.refuses(&wt, &["commit", "-m", "c", "--all"]);
    assert!(err.contains("sub is a submodule"), "{err}");
    assert_eq!(tip(&r, "s/sub"), before);
    // The rest still goes, named.
    r.ok(&wt, &["commit", "-m", "c", "--", "c"]);
    assert_eq!(head_files(&r, &wt), "c");
    assert_eq!(r.git(&wt, &["ls-files", "-s", "sub"]), pin);
    // The submodule as recorded and clean again; the worktree's own file names
    // the commit a sandboxed caller can make, and then it submits.
    let at = pin.split_whitespace().nth(1).unwrap().to_string();
    r.git(&wt.join("sub"), &["checkout", "-q", "-f", "--detach", &at]);
    std::fs::remove_file(wt.join("sub/built.o")).unwrap();
    write(&wt, "d", "d\n");
    let err = r.refuses(&r.main, &["submit", "1", "s/sub"]);
    assert!(
        err.contains("`5w commit s/sub -m <msg> --all`, then submit") && !err.contains("submodule"),
        "{err}"
    );
    r.ok(&r.main, &["commit", "s/sub", "-m", "d", "--all"]);
    r.ok(&r.main, &["submit", "1", "s/sub"]);
}

/// #243: in a bare repository a relative `core.hooksPath` is judged from the worktree the
/// commit is made in, wherever 5w stands: the owner's outside every checkout is taken for
/// 5w's own, one inside the worktree is not.
#[test]
fn a_relative_hooks_path_of_a_bare_repository_is_judged_from_the_worktree_committed_in() {
    let r = Repo::new("commit-hub-hooks");
    let hub = r.root.join("hub.git");
    let (from, to) = (r.main.to_str().unwrap(), hub.to_str().unwrap());
    r.git(&r.root, &["clone", "-q", "--bare", from, to]);
    r.ok(&hub, &["wt", "new", "work/a"]);
    let wt = PathBuf::from(r.ok(&hub, &["wt", "path", "work/a"]).trim());
    let hook = wt.join("../../hooks/pre-commit");
    r.git(&hub, &["config", "core.hooksPath", "../../hooks"]);
    r.ok(&wt, &["hook", "install"]);
    assert!(hook.is_file());
    allowlist(&r, &[to]);
    write(&wt, "one", "1\n");
    r.ok(&hub, &["commit", "work/a", "-m", "one", "--all"]);
    assert_eq!(head_files(&r, &wt), "one");

    r.git(&hub, &["config", "core.hooksPath", ".githooks"]);
    let text = std::fs::read_to_string(&hook).unwrap();
    executable(&wt.join(".githooks/pre-commit"), &text);
    write(&wt, "two", "2\n");
    let err = r.refuses(&hub, &["commit", "work/a", "-m", "two", "--", "two"]);
    assert!(err.contains("the pre-commit hook "), "{err}");
}
