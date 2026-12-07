//! Worktrees and the stacks recorded over them.

use crate::common::*;

#[test]
fn stacks_ship_bottom_first_and_children_reparent() {
    let r = Repo::new("stack");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    r.commit_in(&a, "a", "a\n");
    r.ok(&r.main, &["wt", "new", "s/b", "--from", "s/a"]);
    let b = r.wt("s/b");
    r.commit_in(&b, "b", "b\n");
    assert!(
        r.fails(&r.main, &["ship", "s/b"])
            .contains("ship that first")
    );
    r.ok(&r.main, &["ship", "s/a"]);
    assert_eq!(
        r.git(&r.main, &["config", "git-town-branch.s/b.parent"]),
        "main"
    );
    r.ok(&r.main, &["ship", "s/b"]);
    assert!(r.main.join("b").exists());
}

#[test]
fn reparent_fixes_a_stale_parent_and_refuses_what_is_not_a_lineage() {
    let r = Repo::new("reparent");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.commit_in(&r.wt("s/a"), "a", "a\n");
    // Made from s/a's worktree by mistake, then put back onto main by hand.
    r.ok(&r.wt("s/a"), &["wt", "new", "s/x"]);
    let x = r.wt("s/x");
    r.git(&x, &["reset", "-q", "--hard", "main"]);
    r.commit_in(&x, "x", "x\n");
    assert!(
        r.fails(&r.main, &["ship", "s/x"])
            .contains("ship that first")
    );
    // Not an ancestor, itself, the trunk, missing branches, a cycle.
    assert!(
        r.fails(&r.main, &["wt", "reparent", "s/x", "s/a"])
            .contains("not an ancestor")
    );
    assert!(
        r.fails(&r.main, &["wt", "reparent", "s/x", "s/x"])
            .contains("own parent")
    );
    assert!(
        r.fails(&r.main, &["wt", "reparent", "main", "s/x"])
            .contains("trunk")
    );
    assert!(
        r.fails(&r.main, &["wt", "reparent", "s/x", "nope"])
            .contains("does not exist")
    );
    assert!(
        r.fails(&r.main, &["wt", "reparent", "s/x"])
            .contains("usage")
    );
    r.ok(&r.main, &["wt", "new", "s/y", "--from", "s/a"]);
    r.git(&r.main, &["config", "git-town-branch.s/a.parent", "s/y"]);
    assert!(
        r.fails(&r.main, &["wt", "reparent", "s/y", "s/a"])
            .contains("cycle")
    );
    r.git(&r.main, &["config", "git-town-branch.s/a.parent", "main"]);
    let out = r.ok(&r.main, &["wt", "reparent", "s/x", "main"]);
    assert!(out.contains("child of main, was s/a"), "{out}");
    assert_eq!(
        r.git(&r.main, &["config", "git-town-branch.s/x.parent"]),
        "main"
    );
    r.ok(&r.main, &["ship", "s/x"]);
    assert!(r.main.join("x").exists());
}

#[test]
fn a_stack_recorded_on_the_trunk_is_flagged_by_doctor_and_wt_ls() {
    let r = Repo::new("misstack");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    r.commit_in(&a, "a", "a\n");
    // Made from inside s/a's worktree: stacked on s/a, and nothing to flag.
    r.ok(&a, &["wt", "new", "s/b"]);
    assert_eq!(
        r.git(&r.main, &["config", "git-town-branch.s/b.parent"]),
        "s/a"
    );
    r.commit_in(&r.wt("s/b"), "b", "b\n");
    assert!(!r.ok(&r.main, &["doctor"]).contains("records main"));
    // Made from the trunk's checkout, then moved onto s/a's work by hand.
    r.ok(&r.main, &["wt", "new", "s/c"]);
    let c = r.wt("s/c");
    r.git(&c, &["reset", "-q", "--hard", "s/b"]);
    r.commit_in(&c, "c", "c\n");
    let fix = "s/c holds s/b's unshipped commits but records main as its parent — `git config git-town-branch.s/c.parent s/b`";
    let out = r.ok(&r.main, &["doctor"]);
    assert!(out.contains(fix), "{out}");
    assert!(!out.contains("s/b holds"), "{out}");
    let out = r.ok(&r.main, &["wt", "ls"]);
    assert!(out.contains(fix), "{out}");
    r.git(&r.main, &["config", "git-town-branch.s/c.parent", "s/b"]);
    assert!(!r.ok(&r.main, &["wt", "ls"]).contains("note:"));
}

#[test]
fn a_stack_note_never_names_a_backup_or_a_child() {
    let r = Repo::new("misstackfp");
    r.ok(&r.main, &["wt", "new", "s/b"]);
    let b = r.wt("s/b");
    r.commit_in(&b, "b", "one\n");
    r.commit_in(&b, "b", "two\n");
    // A backup made with git: s/b holds it, and it is no parent.
    r.git(&r.main, &["branch", "backup", "s/b~1"]);
    let out = r.ok(&r.main, &["doctor"]);
    assert!(!out.contains("holds"), "{out}");
    // A child made on s/b, which then moves on: s/b holds the child's tip.
    r.ok(&b, &["wt", "new", "s/c"]);
    r.commit_in(&b, "b", "three\n");
    let out = r.ok(&r.main, &["doctor"]);
    assert!(!out.contains("holds"), "{out}");
    assert!(!r.ok(&r.main, &["wt", "ls"]).contains("note:"));
}

/// A branch with `link` committed as a symlink to `target`, on task #1.
fn branch_with_symlink(
    name: &str,
    link: &str,
    target: impl Fn(&std::path::Path) -> String,
) -> (Repo, std::path::PathBuf) {
    let r = Repo::new(name);
    std::fs::write(r.main.join(".worktree-links"), "cache/*\n").unwrap();
    r.ok(&r.main, &["add", "write the thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    std::fs::create_dir_all(wt.join(link).parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(target(&r.main), wt.join(link)).unwrap();
    r.git(&wt, &["add", "-f", link]);
    r.git(&wt, &["commit", "-qm", "edit link"]);
    (r, wt)
}

#[test]
fn submit_and_ship_refuse_a_wt_link_symlink_committed() {
    let (r, wt) = branch_with_symlink("locallink", "cache/a", |_| "/nowhere/else".into());
    let args = ["submit", "1"];
    let err = refusal(&r.cli(&wt, &args), &args);
    assert!(
        err.contains("cache/a") && err.contains("git rm --cached"),
        "{err}"
    );
    assert_eq!(err.lines().count(), 1, "{err}");
    // Ship refuses even with --force: this is a safety check, not the review gate.
    let args = ["ship", "--force", "core/thing"];
    let err = refusal(&r.cli(&r.main, &args), &args);
    assert!(
        err.contains("cache/a") && err.contains(".gitignore"),
        "{err}"
    );
}

#[test]
fn submit_and_ship_refuse_an_absolute_symlink_into_the_primary() {
    let (r, wt) = branch_with_symlink("localabs", "other/x", |main| {
        main.join("data/x").display().to_string()
    });
    let args = ["submit", "1"];
    let err = refusal(&r.cli(&wt, &args), &args);
    assert!(err.contains("other/x"), "{err}");
    let args = ["ship", "--force", "core/thing"];
    assert!(refusal(&r.cli(&r.main, &args), &args).contains("other/x"));
}

#[test]
fn a_relative_symlink_submits_and_an_absolute_one_elsewhere_too() {
    let (r, wt) = branch_with_symlink("relink", "other/rel", |_| "../thing.txt".into());
    std::os::unix::fs::symlink("/usr/bin/env", wt.join("elsewhere")).unwrap();
    r.git(&wt, &["add", "elsewhere"]);
    r.git(&wt, &["commit", "-qm", "edit elsewhere"]);
    r.ok(&wt, &["submit", "1"]);
}

#[test]
fn lint_over_a_range_flags_a_committed_local_symlink() {
    let r = Repo::new("lintlink");
    std::fs::write(r.main.join(".worktree-links"), "cache/*\n").unwrap();
    std::fs::create_dir_all(r.main.join("cache")).unwrap();
    std::os::unix::fs::symlink("/nowhere", r.main.join("cache/a")).unwrap();
    r.git(&r.main, &["add", "-f", "cache/a"]);
    r.git(&r.main, &["commit", "-qm", "oops"]);
    let args = ["lint", "main~1..main"];
    let err = r.fails(&r.main, &args);
    assert!(
        err.contains("cache/a") && err.contains("git rm --cached"),
        "{err}"
    );
}

#[test]
fn wt_link_warns_about_a_linked_path_nothing_ignores() {
    let r = Repo::new("linkwarn");
    std::fs::write(r.main.join(".worktree-links"), ".env\n.cache\n").unwrap();
    std::fs::write(r.main.join(".env"), "x\n").unwrap();
    std::fs::write(r.main.join(".cache"), "x\n").unwrap();
    std::fs::write(r.main.join(".git/info/exclude"), ".env\n").unwrap();
    let o = r.cli(&r.main, &["wt", "new", "core/thing"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("not gitignored: .cache") && !err.contains(".env"),
        "{err}"
    );
}

/// A repository whose trunk has a submodule `sub`, a worktree `core/thing` with it
/// checked out and a linked `cache/a`.
fn worktree_with_submodule(name: &str) -> (Repo, std::path::PathBuf, std::path::PathBuf) {
    let r = Repo::new(name);
    let up = r.root.join("up");
    std::fs::create_dir_all(&up).unwrap();
    r.git(&up, &["init", "-q", "-b", "main"]);
    r.commit_in(&up, "f", "1\n");
    let add = ["-c", "protocol.file.allow=always", "submodule"];
    let mut a = add.to_vec();
    a.extend(["add", "-q", up.to_str().unwrap(), "sub"]);
    r.git(&r.main, &a);
    std::fs::write(r.main.join(".worktree-links"), "cache/*\n").unwrap();
    std::fs::create_dir_all(r.main.join("cache")).unwrap();
    std::fs::write(r.main.join("cache/a"), "x\n").unwrap();
    std::fs::write(r.main.join(".gitignore"), "cache/\n").unwrap();
    r.git(&r.main, &["add", ".gitignore", ".worktree-links"]);
    r.git(&r.main, &["commit", "-qm", "add submodule"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    let mut u = add.to_vec();
    u.extend(["update", "-q", "--init", "sub"]);
    r.git(&wt, &u);
    assert!(wt.join("sub/f").exists());
    (r, wt, up)
}

#[test]
fn wt_rm_removes_a_worktree_holding_clean_submodules() {
    let (r, wt, _) = worktree_with_submodule("subclean");
    let out = r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(out.contains("dropped 1 submodule"), "{out}");
    assert!(!wt.exists());
}

#[test]
fn wt_rm_refuses_a_submodule_commit_no_remote_has() {
    let (r, wt, _) = worktree_with_submodule("subunpushed");
    r.commit_in(&wt.join("sub"), "f", "2\n");
    // Committed in the superproject too (else the worktree is dirty and the
    // older check refuses): the recorded gitlink does not make the commit safe.
    r.git(&wt, &["commit", "-qam", "bump sub"]);
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(
        err.contains("submodule sub") && err.contains("commits no remote has"),
        "{err}"
    );
    assert!(wt.join("cache/a").exists(), "links were stripped");
    r.ok(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(!wt.exists());
}

#[test]
fn wt_rm_refuses_a_nested_submodule_commit_no_remote_has() {
    let (r, wt, up) = worktree_with_submodule("subnested");
    fn with<'a>(extra: &[&'a str]) -> Vec<&'a str> {
        let mut a = vec!["-c", "protocol.file.allow=always"];
        a.extend(extra);
        a
    }
    // The outer submodule's upstream gains a submodule of its own.
    let inner_up = r.root.join("inner_up");
    std::fs::create_dir_all(&inner_up).unwrap();
    r.git(&inner_up, &["init", "-q", "-b", "main"]);
    r.commit_in(&inner_up, "g", "1\n");
    r.git(
        &up,
        &with(&[
            "submodule",
            "add",
            "-q",
            inner_up.to_str().unwrap(),
            "inner",
        ]),
    );
    r.git(&up, &["commit", "-qm", "add inner"]);
    let sub = wt.join("sub");
    r.git(&sub, &["pull", "-q", "origin", "main"]);
    r.git(
        &sub,
        &with(&["submodule", "update", "-q", "--init", "inner"]),
    );
    assert!(sub.join("inner/g").exists());
    // Only the nested commit is unpublished: sub's own commit is pushed.
    r.commit_in(&sub.join("inner"), "g", "2\n");
    r.git(&sub, &["commit", "-qam", "bump inner"]);
    r.git(&sub, &["push", "-q", "origin", "HEAD:refs/heads/keep"]);
    r.git(&wt, &["commit", "-qam", "bump sub"]);
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(
        err.contains("submodule sub/inner") && err.contains("commits no remote has"),
        "{err}"
    );
    assert!(wt.join("cache/a").exists(), "links were stripped");
    r.ok(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(!wt.exists());
}

#[test]
fn ship_removes_a_worktree_holding_a_clean_submodule() {
    let (r, wt, _) = worktree_with_submodule("subship");
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&r.main, &["ship", "--ff", "core/thing"]);
    assert!(r.main.join("thing.txt").exists());
    assert!(!wt.exists());
}

/// Point the `.git` gitfile at `dir` at another repository, as anyone who can
/// write the checkout can.
fn repoint(dir: &std::path::Path, to: &std::path::Path) {
    std::fs::write(
        dir.join(".git"),
        format!("gitdir: {}\n", to.join(".git").display()),
    )
    .unwrap();
}

#[test]
fn a_worktree_gitfile_naming_another_repository_is_never_followed() {
    let r = Repo::new("gitfile");
    r.ok(&r.main, &["add", "thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.commit_in(&wt, "thing.txt", "1\n");
    r.ok(&r.main, &["wt", "new", "core/gone"]);
    let gone = r.wt("core/gone");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    repoint(&wt, &evil);
    repoint(&gone, &evil);
    for args in [
        &["submit", "1", "core/thing"][..],
        &["doctor"],
        &["wt", "ls"],
        &["wt", "prune", "--yes"],
        &["wt", "rm", "core/gone"],
        &["ship", "--force", "core/thing"],
    ] {
        let o = r.cli(&r.main, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_ne!(o.status.code(), Some(101), "5w {args:?} panicked: {err}");
        assert!(
            !marker.exists(),
            "5w {args:?} ran git in the repository a gitfile names: {err}"
        );
    }
}

#[test]
fn wt_rm_never_runs_git_in_the_repository_a_submodule_gitfile_names() {
    let (r, wt, _) = worktree_with_submodule("subgitfile");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    repoint(&wt.join("sub"), &evil);
    let o = r.cli(&r.main, &["wt", "rm", "core/thing"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!marker.exists(), "{err}");
    r.ok(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(!marker.exists());
    assert!(!wt.exists());
    assert!(
        evil.join("evil").exists(),
        "the other repository's files were touched"
    );
}
