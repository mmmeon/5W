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

/// A sandbox may mount `.git/config` read-only. A directory where git takes its lock
/// makes every config write fail the same way, while reads still work.
fn lock_config(r: &Repo) {
    std::fs::create_dir(r.main.join(".git/config.lock")).unwrap();
}

#[test]
fn wt_new_and_ship_carry_on_when_git_config_cannot_be_written() {
    let r = Repo::new("roconfig");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.commit_in(&r.wt("s/a"), "a", "a\n");
    r.ok(&r.main, &["wt", "new", "s/b", "--from", "s/a"]);
    lock_config(&r);

    // The branch and its worktree are made; only the lineage is missing, and the note
    // names the command that records it.
    let out = r.ok(&r.main, &["wt", "new", "s/c", "--from", "s/a"]);
    assert!(out.contains("`5w wt reparent s/c s/a`"), "{out}");
    assert!(r.wt("s/c").join("README").exists());

    // Landing goes through; re-parenting s/b is noted, not fatal; s/a's branch goes.
    let out = r.ok(&r.main, &["ship", "s/a"]);
    assert!(out.contains("`5w wt reparent s/b main`"), "{out}");
    assert!(r.main.join("a").exists());
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
    assert!(!out.contains("warning"), "{out}");

    // Recording the lineage is all reparent and setup do: they refuse, in one line.
    let err = r.refuses(&r.main, &["wt", "reparent", "s/c", "main"]);
    assert!(
        err.contains(".git/config") && err.contains("where"),
        "{err}"
    );
    let err = r.refuses(&r.main, &["wt", "setup"]);
    assert!(
        err.contains(".git/config") && err.contains("5w wt setup"),
        "{err}"
    );
    // Refused before the hook went in, not after.
    assert!(!r.main.join(".git/hooks/pre-commit").exists());
}

/// A sandbox may mount `.git/worktrees` read-only: git keeps there the directory of
/// each worktree it adds or removes. 5w refuses those before it changes anything.
fn worktrees_read_only(r: &Repo) -> ReadOnly {
    ReadOnly::new(r.main.join(".git/worktrees"))
}

fn is_read_only_refusal(err: &str) {
    assert!(
        err.contains(".git/worktrees") && err.contains("where it can be"),
        "{err}"
    );
}

#[test]
fn wt_new_and_add_refuse_before_making_a_branch_when_git_worktrees_is_read_only() {
    let r = Repo::new("rowtnew");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.git(&r.main, &["branch", "s/c"]);
    let ro = worktrees_read_only(&r);
    is_read_only_refusal(&r.refuses(&r.main, &["wt", "new", "s/b"]));
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/b"]), "");
    is_read_only_refusal(&r.refuses(&r.main, &["wt", "add", "s/c"]));
    // Nothing is left to trip a retry where the directory can be written.
    drop(ro);
    r.ok(&r.main, &["wt", "new", "s/b"]);
    r.ok(&r.main, &["wt", "add", "s/c"]);
}

#[test]
fn wt_rm_refuses_before_dropping_submodules_or_links_when_git_worktrees_is_read_only() {
    let (r, wt, _) = worktree_with_submodule("rowtrm");
    let ro = worktrees_read_only(&r);
    is_read_only_refusal(&r.refuses(&r.main, &["wt", "rm", "core/thing"]));
    assert!(wt.join("sub/f").exists());
    assert!(wt.join("cache/a").symlink_metadata().is_ok());
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    drop(ro);
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(!wt.exists());
}

#[test]
fn wt_prune_refuses_before_removing_anything_when_git_worktrees_is_read_only() {
    let r = Repo::new("rowtprune");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.ok(&r.main, &["wt", "new", "s/b"]);
    let (a, b) = (r.wt("s/a"), r.wt("s/b"));
    let ro = worktrees_read_only(&r);
    // Listing writes nothing, so it still runs.
    let out = r.ok(&r.main, &["wt", "prune"]);
    assert!(out.contains("s/a") && out.contains("s/b"), "{out}");
    is_read_only_refusal(&r.refuses(&r.main, &["wt", "prune", "--yes"]));
    for (br, dir) in [("s/a", &a), ("s/b", &b)] {
        assert_ne!(r.git(&r.main, &["branch", "--list", br]), "");
        assert!(dir.join("README").exists());
    }
    drop(ro);
    r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(!a.exists() && !b.exists());
}

#[test]
fn ship_refuses_before_landing_a_branch_whose_worktree_cannot_be_removed() {
    let r = Repo::new("rowtship");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.commit_in(&r.wt("s/a"), "a", "a\n");
    // A branch with no worktree left: shipping it touches no worktree.
    r.ok(&r.main, &["wt", "new", "s/c"]);
    r.commit_in(&r.wt("s/c"), "c", "c\n");
    r.ok(&r.main, &["wt", "rm", "s/c"]);
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    let ro = worktrees_read_only(&r);
    is_read_only_refusal(&r.refuses(&r.main, &["ship", "s/a"]));
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
    assert!(!r.main.join("a").exists());
    assert_ne!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
    r.ok(&r.main, &["ship", "s/c"]);
    assert!(r.main.join("c").exists());
    drop(ro);
    r.ok(&r.main, &["ship", "s/a", "--sync"]);
    assert!(r.main.join("a").exists());
}

/// What would not touch a worktree is not refused: a branch with none needs only refs.
#[test]
fn wt_prune_removes_branches_without_a_worktree_when_git_worktrees_is_read_only() {
    let r = Repo::new("rowtprunebare");
    // A worktree that stays, with work on it, keeps `.git/worktrees` in being.
    r.ok(&r.main, &["wt", "new", "s/keep"]);
    r.commit_in(&r.wt("s/keep"), "k", "k\n");
    r.ok(&r.main, &["wt", "new", "s/old"]);
    r.ok(&r.main, &["wt", "rm", "s/old"]);
    let _ro = worktrees_read_only(&r);
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(out.contains("removed s/old (no worktree)"), "{out}");
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/old"]), "");
}

#[test]
fn ship_accepted_with_nothing_accepted_runs_when_git_worktrees_is_read_only() {
    let r = Repo::new("rowtshipnone");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let _ro = worktrees_read_only(&r);
    let out = r.ok(&r.main, &["ship", "--accepted"]);
    assert!(out.contains("no accepted branch"), "{out}");
}

/// The command a refusal hands back runs elsewhere: it names what the current
/// directory decided (the branch shipped, the parent branched from).
#[test]
fn read_only_refusals_name_what_the_current_directory_decided() {
    let r = Repo::new("rorerun");
    r.ok(&r.main, &["wt", "new", "s/x"]);
    let x = r.wt("s/x");
    r.commit_in(&x, "x", "x\n");
    let ro = worktrees_read_only(&r);
    let err = r.refuses(&x, &["wt", "new", "s/b"]);
    assert!(err.contains("`5w wt new s/b --from s/x`"), "{err}");
    let err = r.refuses(&x, &["ship", "--force"]);
    assert!(err.contains("`5w ship --force s/x`"), "{err}");
    // A multi-line message stays on the one line, quoted to paste back.
    let err = r.refuses(&x, &["ship", "--force", "-m", "subject\n\nbody"]);
    assert!(err.contains(r"-m $'subject\n\nbody' s/x`"), "{err}");
    drop(ro);
}

/// `--accepted` lands each branch whole, worktree and branch removed, and stops before
/// landing the first whose worktree could not be: nothing is left half done.
#[test]
fn ship_accepted_stops_before_landing_a_branch_whose_worktree_cannot_be_removed() {
    let r = Repo::new("rowtshipacc");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    for (id, b, f) in [("1", "s/a", "a"), ("2", "s/b", "b")] {
        r.ok(&r.main, &["wt", "new", b]);
        let w = r.wt(b);
        r.commit_in(&w, f, &format!("{f}\n"));
        r.ok(&w, &["submit", id]);
    }
    r.ok(&r.main, &["accept", "1", "2"]);
    let b = r.wt("s/b");
    let tip = r.git(&r.main, &["rev-parse", "s/b"]);
    // Only s/b's own directory under .git/worktrees, as a sandbox mounts one.
    let ro = ReadOnly::new(r.main.join(".git/worktrees/s-b"));
    let err = r.fails(&r.main, &["ship", "--accepted", "--sync"]);
    assert!(
        err.contains("stopped at s/b") && err.contains("shipped s/a"),
        "{err}"
    );
    assert!(err.contains("where it can be"), "{err}");
    assert!(r.main.join("a").exists() && !r.main.join("b").exists());
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
    assert_eq!(r.git(&r.main, &["rev-parse", "s/b"]), tip);
    assert!(b.join("b").exists());
    drop(ro);
    r.ok(&r.main, &["ship", "--accepted", "--sync"]);
    assert!(r.main.join("b").exists() && !b.exists());
}

/// Each command makes its own refusals first: a usage error or an ineligible target
/// is not reported as a directory it would never have written.
#[test]
fn a_read_only_git_dir_does_not_mask_a_commands_own_refusal() {
    let r = Repo::new("rowtmask");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("require_task = false", "require_task = true"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "require a task"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.commit_in(&r.wt("s/a"), "a", "a\n");
    let _ro = worktrees_read_only(&r);
    for (args, own) in [
        (&["wt", "new"][..], "usage: 5w wt new"),
        (&["wt", "new", "--bogus", "x"][..], "unknown flag --bogus"),
        (&["wt", "new", "bad..name"][..], "not a valid branch name"),
        (&["wt", "rm", "s/none"][..], "no worktree for s/none"),
        (&["ship", "s/a"][..], "no task names branch:s/a"),
    ] {
        let err = r.refuses(&r.main, args);
        assert!(err.contains(own), "{args:?}: {err}");
    }
}

/// `-m` takes the next argument as the message, `--help` included: that is no reason
/// to skip the check, and nothing lands.
#[test]
fn a_message_that_reads_as_help_does_not_skip_the_check() {
    let r = Repo::new("rowthelp");
    r.ok(&r.main, &["wt", "new", "s/x"]);
    let w = r.wt("s/x");
    r.commit_in(&w, "x", "x\n");
    r.commit_in(&w, "y", "y\n");
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    let _ro = worktrees_read_only(&r);
    is_read_only_refusal(&r.refuses(&r.main, &["ship", "s/x", "--force", "-m", "--help"]));
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
    assert!(w.join("x").exists() && w.join("y").exists());
}

/// The worktree root takes a new worktree's directory and gives up a removed one's.
#[test]
fn wt_new_and_rm_refuse_before_changing_anything_when_the_worktree_root_is_read_only() {
    let r = Repo::new("rowtroot");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    let root = a.parent().unwrap().to_path_buf();
    let ro = ReadOnly::new(root.clone());
    let root_named = |err: &str| {
        assert!(
            err.contains(&root.display().to_string()) && err.contains("where it can be"),
            "{err}"
        )
    };
    root_named(&r.refuses(&r.main, &["wt", "new", "s/b"]));
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/b"]), "");
    root_named(&r.refuses(&r.main, &["wt", "rm", "s/a"]));
    assert!(a.join("README").exists());
    assert_eq!(r.git(&a, &["status", "--porcelain"]), "");
    drop(ro);
    r.ok(&r.main, &["wt", "new", "s/b"]);
    r.ok(&r.main, &["wt", "rm", "s/a"]);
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
fn wt_rm_drops_the_record_of_a_worktree_whose_folder_is_gone() {
    let r = Repo::new("gonewt");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.ok(&r.main, &["wt", "new", "s/b"]);
    let (a, b) = (r.wt("s/a"), r.wt("s/b"));
    std::fs::remove_dir_all(&a).unwrap();
    std::fs::remove_dir_all(&b).unwrap();
    let out = r.ok(&r.main, &["wt", "rm", "s/a"]);
    assert!(out.contains("already gone"), "{out}");
    let list = r.git(&r.main, &["worktree", "list"]);
    assert!(!list.contains(&*a.to_string_lossy()), "{list}");
    // Only that branch's record: the other stale one stays for its own rm.
    assert!(list.contains(&*b.to_string_lossy()), "{list}");
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/a"]), "  s/a");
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
