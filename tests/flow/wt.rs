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

#[test]
fn wt_new_reads_a_worktree_inside_the_checkout_as_its_own() {
    let r = Repo::new("linkinside");
    std::fs::write(r.main.join(".worktree-links"), ".cache\n").unwrap();
    std::fs::write(r.main.join(".cache"), "x\n").unwrap();
    // The worktree root inside the checkout, which the checkout ignores: asked
    // of the checkout, everything in a worktree there is ignored.
    std::fs::write(r.main.join(".git/info/exclude"), "/inside/\n").unwrap();
    let mut c = Command::new(bin5w());
    c.args(["wt", "new", "core/thing"]).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c
        .env("FIVEW_WT_ROOT", r.main.join("inside"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(err.contains("not gitignored: .cache"), "{err}");
}

/// `.5w.toml` with `extra` added to its `[worktrees]` table, committed on the trunk.
fn commit_worktrees_settings(r: &Repo, extra: &str) {
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let line = "links_file = \".worktree-links\"";
    let committed = cfg.replace(line, &format!("{line}\n{extra}"));
    assert_ne!(committed, cfg);
    r.commit_in(&r.main, ".5w.toml", &committed);
}

#[test]
fn hardened_a_committed_root_does_not_move_where_worktrees_go() {
    let r = Repo::new("hardroot");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    commit_worktrees_settings(&r, "root = \"../moved\"");
    let o = r.cli_with_relative_wt(&r.main, &["wt", "new", "core/x"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("worktrees.root is not read while")
            && err.contains("`git config 5w.worktreeRoot <dir>`"),
        "{err}"
    );
    // The default, beside the repository: not where the checkout says.
    assert!(r.root.join("repo-wt/core-x").is_dir(), "{err}");
    assert!(!r.root.join("moved").exists(), "{err}");
    r.git(&r.main, &["branch", "core/y"]);
    r.ok_with_relative_wt(&r.main, &["wt", "add", "core/y"]);
    assert!(r.root.join("repo-wt/core-y").is_dir());
    assert!(!r.root.join("moved").exists());
    let out = r.ok(&r.main, &["doctor"]);
    assert!(
        out.contains("note: worktrees.root is not read while"),
        "{out}"
    );
    // The owner's git config names the root, and the note goes.
    r.git(&r.main, &["config", "5w.worktreeRoot", "../owner-wt"]);
    let out = r.ok_with_relative_wt(&r.main, &["wt", "new", "core/z"]);
    assert!(r.root.join("owner-wt/core-z").is_dir(), "{out}");
    assert!(!out.contains("is not read while"), "{out}");
    assert!(!r.ok(&r.main, &["doctor"]).contains("is not read while"));
}

#[test]
fn hardened_a_root_not_beside_the_repository_is_refused_in_one_line() {
    let r = Repo::new("hardout");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    r.git(&r.main, &["branch", "core/y"]);
    let far = r.root.join("far/away");
    std::fs::create_dir_all(&far).unwrap();
    std::os::unix::fs::symlink(&far, r.root.join("lnk")).unwrap();
    std::os::unix::fs::symlink(r.root.join("nowhere"), r.root.join("dangle")).unwrap();
    let refused = |root: &str, why: &str| {
        r.git(&r.main, &["config", "5w.worktreeRoot", root]);
        for args in [["wt", "new", "core/x"], ["wt", "add", "core/y"]] {
            let err = refusal(&r.cli_with_relative_wt(&r.main, &args), &args);
            assert!(
                err.contains(why) && err.contains("`git config 5w.worktreeRoot <dir>`"),
                "{root}: {err}"
            );
        }
        assert!(
            !r.git(&r.main, &["branch", "--list", "core/x"])
                .contains("core/x")
        );
    };
    let beside = "is not a directory directly inside the repository's parent directory";
    refused("../far/away", beside);
    // Beside it by name, elsewhere through a symlink.
    refused("../lnk", beside);
    refused("../repo-wt/../..", beside);
    refused(".", "is the repository itself");
    // A symlink to nothing is refused before the branch is made, not by git after.
    refused("../dangle", "leads through a symlink to nothing");
    // The environment's root is held to the same rule.
    let args = ["wt", "new", "core/x"];
    let mut c = Command::new(bin5w());
    c.args(args).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.env("FIVEW_WT_ROOT", &far).output().unwrap();
    let err = refusal(&o, &args);
    assert!(
        err.contains(beside) && err.contains("FIVEW_WT_ROOT"),
        "{err}"
    );
    assert_eq!(std::fs::read_dir(&far).unwrap().count(), 0);
}

#[test]
fn hardened_wt_link_and_wt_install_read_only_git_config() {
    let r = Repo::new("hardlinks");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    r.commit_in(&r.main, ".gitignore", "cache/\nowner-ran\ncommitted-ran\n");
    commit_worktrees_settings(&r, "install = \"touch committed-ran\"");
    // The links file, edited in the working tree.
    std::fs::write(r.main.join(".worktree-links"), "cache/*\n").unwrap();
    std::fs::create_dir_all(r.main.join("cache")).unwrap();
    std::fs::write(r.main.join("cache/a"), "x\n").unwrap();
    let o = r.cli(&r.main, &["wt", "new", "core/x", "--install"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("worktrees.install, worktrees.links_file are not read while")
            && err.contains("`git config 5w.install <command>`")
            && err.contains("`git config --add 5w.link <pattern> (a line each)`"),
        "{err}"
    );
    let wt = r.wt("core/x");
    let linked = || wt.join("cache/a").symlink_metadata().is_ok();
    assert!(!linked() && !wt.join("committed-ran").exists(), "{err}");
    r.ok(&wt, &["wt", "link"]);
    let out = r.ok(&wt, &["wt", "install"]);
    assert!(out.contains("no 5w.install in git config"), "{out}");
    assert!(!linked() && !wt.join("committed-ran").exists(), "{out}");
    // What the owner sets in git config is what they use.
    r.git(&r.main, &["config", "5w.install", "touch owner-ran"]);
    r.git(&r.main, &["config", "--add", "5w.link", "cache/*"]);
    let out = r.ok(&wt, &["wt", "link"]);
    assert!(linked() && !out.contains("is not read while"), "{out}");
    // Run by a person: at a terminal (off one, outside a sandbox, it is refused below).
    let (ok, out) = at_a_terminal(&r, &wt, &["wt", "install"], None);
    assert!(ok, "{out}");
    assert!(wt.join("owner-ran").exists() && !wt.join("committed-ran").exists());
}

#[test]
fn hardened_install_outside_a_sandbox_and_off_a_terminal_runs_nothing() {
    let r = Repo::new("hardinstall");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    r.commit_in(&r.main, ".gitignore", "ran\n");
    r.git(&r.main, &["config", "5w.install", "touch ran"]);
    let why = "install not run: 5w is not sandboxed";
    // The worktree is made, its install skipped, saying where to run it.
    for (branch, args) in [
        ("core/x", &["wt", "new", "core/x", "--install"][..]),
        ("core/y", &["wt", "add", "core/y", "--install"]),
    ] {
        if args[1] == "add" {
            r.git(&r.main, &["branch", branch]);
        }
        let out = r.ok(&r.main, args);
        let wt = r.wt(branch);
        assert!(wt.is_dir() && !wt.join("ran").exists(), "{out}");
        let line = out.lines().find(|l| l.contains(why)).unwrap_or_default();
        let fix = format!("run `5w wt install {}` inside the sandbox", wt.display());
        assert!(line.contains(&fix), "{out}");
    }
    let wt = r.wt("core/x");
    let err = r.refuses(&wt, &["wt", "install"]);
    assert!(err.contains(why), "{err}");
    // What a caller who owns .git can do to it does not read as a sandbox.
    let git = r.main.join(".git");
    let mode = |m: u32| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(m)).unwrap();
    };
    mode(0o555);
    let o = r.cli(&wt, &["wt", "install"]);
    mode(0o755);
    let err = refusal(&o, &["wt", "install"]);
    assert!(err.contains(why) && !wt.join("ran").exists(), "{err}");
    std::fs::create_dir(git.join("config.lock")).unwrap();
    let err = r.refuses(&wt, &["wt", "install"]);
    std::fs::remove_dir(git.join("config.lock")).unwrap();
    assert!(err.contains(why) && !wt.join("ran").exists(), "{err}");
    // A person at a terminal still installs.
    let (ok, out) = at_a_terminal(&r, &wt, &["wt", "install"], None);
    assert!(ok && wt.join("ran").exists(), "{out}");
}

#[test]
fn without_the_allowlist_the_checkout_sets_the_worktree_settings_as_before() {
    let r = Repo::new("softwt");
    r.commit_in(&r.main, ".gitignore", "cache/\nowner-ran\ncommitted-ran\n");
    commit_worktrees_settings(
        &r,
        "root = \"../custom-wt\"\ninstall = \"touch committed-ran\"",
    );
    std::fs::write(r.main.join(".worktree-links"), "cache/*\n").unwrap();
    std::fs::create_dir_all(r.main.join("cache")).unwrap();
    std::fs::write(r.main.join("cache/a"), "x\n").unwrap();
    // The git config keys are read only while the allowlist exists.
    r.git(&r.main, &["config", "5w.worktreeRoot", "../owner-wt"]);
    r.git(&r.main, &["config", "5w.install", "touch owner-ran"]);
    r.git(&r.main, &["config", "5w.link", "nothing/*"]);
    let out = r.ok_with_relative_wt(&r.main, &["wt", "new", "core/x", "--install"]);
    let wt = r.root.join("custom-wt/core-x");
    assert!(wt.join("cache/a").symlink_metadata().is_ok(), "{out}");
    assert!(wt.join("committed-ran").exists() && !wt.join("owner-ran").exists());
    // Off a terminal and outside a sandbox, as without the allowlist it always did.
    std::fs::remove_file(wt.join("committed-ran")).unwrap();
    r.ok_with_relative_wt(&wt, &["wt", "install"]);
    assert!(wt.join("committed-ran").exists());
    assert!(!r.root.join("owner-wt").exists(), "{out}");
    assert!(!out.contains("is not read while"), "{out}");
    assert!(!r.ok(&r.main, &["doctor"]).contains("is not read while"));
    // Worktrees as the repository's own siblings are a layout too.
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.commit_in(&r.main, ".5w.toml", &cfg.replace("../custom-wt", ".."));
    r.ok_with_relative_wt(&r.main, &["wt", "new", "core/y"]);
    assert!(r.root.join("core-y").is_dir());
    // And as subdirectories of the checkout itself.
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.commit_in(
        &r.main,
        ".5w.toml",
        &cfg.replace("root = \"..\"", "root = \".\""),
    );
    r.ok_with_relative_wt(&r.main, &["wt", "new", "core/z"]);
    assert!(r.main.join("core-z").is_dir());
    r.git(&r.main, &["branch", "core/w"]);
    r.ok_with_relative_wt(&r.main, &["wt", "add", "core/w"]);
    assert!(r.main.join("core-w").is_dir());
    let out = r.ok_with_relative_wt(&r.main, &["wt", "prune"]);
    assert!(
        out.contains("remove core/z") && out.contains("remove core/w"),
        "{out}"
    );
}

#[test]
fn a_root_that_cannot_hold_a_worktree_is_refused_before_the_branch_is_made() {
    let r = Repo::new("rootnothing");
    // Without the allowlist: a root that is a symlink to nothing, from .5w.toml.
    std::os::unix::fs::symlink(r.root.join("nowhere"), r.root.join("dangle")).unwrap();
    commit_worktrees_settings(&r, "root = \"../dangle\"");
    let args = ["wt", "new", "core/x"];
    let err = refusal(&r.cli_with_relative_wt(&r.main, &args), &args);
    assert!(
        err.contains("leads through a symlink to nothing")
            && err.contains("point worktrees.root in .5w.toml"),
        "{err}"
    );
    assert!(
        !r.git(&r.main, &["branch", "--list", "core/x"])
            .contains("core/x")
    );
    // `/`, which the write check refused already, by name.
    let mut c = Command::new(bin5w());
    c.args(args).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.env("FIVEW_WT_ROOT", "/").output().unwrap();
    let err = refusal(&o, &args);
    assert!(err.contains("is the filesystem root"), "{err}");
}

#[test]
fn doctor_reports_a_worktree_root_wt_new_refuses() {
    let r = Repo::new("doctorroot");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    r.ok_with_relative_wt(&r.main, &["doctor"]);
    r.git(&r.main, &["config", "5w.worktreeRoot", "../far/away"]);
    let o = r.cli_with_relative_wt(&r.main, &["doctor"]);
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    assert_eq!(o.status.code(), Some(1), "{out}");
    let line: Vec<&str> = out
        .lines()
        .filter(|l| l.contains("worktree root"))
        .collect();
    assert_eq!(line.len(), 1, "{out}");
    assert!(
        line[0].contains("is not a directory directly inside")
            && line[0].contains("`git config 5w.worktreeRoot <dir>`"),
        "{out}"
    );
}

#[test]
fn hardened_wt_prune_with_a_refused_root_keeps_worktrees_and_drops_the_rest() {
    let r = Repo::new("hardprune");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    r.ok_with_relative_wt(&r.main, &["wt", "new", "core/a"]);
    let a = r.root.join("repo-wt/core-a");
    r.git(&r.main, &["branch", "core/b"]);
    r.git(&r.main, &["config", "5w.worktreeRoot", "../far/away"]);
    let out = r.ok_with_relative_wt(&r.main, &["wt", "prune", "--yes"]);
    assert!(
        out.contains("no worktree is removed until it is fixed")
            && out.contains("kept core/a — the worktree root is refused"),
        "{out}"
    );
    assert!(a.is_dir(), "{out}");
    assert!(
        r.git(&r.main, &["branch", "--list", "core/a"])
            .contains("core/a")
    );
    assert!(
        !r.git(&r.main, &["branch", "--list", "core/b"])
            .contains("core/b"),
        "{out}"
    );
}

#[test]
fn hardened_a_links_file_value_the_checkout_wrote_is_never_echoed() {
    let r = Repo::new("hardecho");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let hostile = "li'\"`$(id)x";
    commit_worktrees_settings(&r, "links_file = \"li'\\\"`$(id)x\"");
    std::fs::write(r.main.join(hostile), "cache/*\n").unwrap();
    let o = r.cli(&r.main, &["wt", "new", "core/x"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("worktrees.links_file is not read while"),
        "{err}"
    );
    let wt = r.wt("core/x");
    let mut outs = vec![format!("{}{err}", String::from_utf8_lossy(&o.stdout))];
    outs.push(r.ok(&wt, &["wt", "link"]));
    outs.push(r.ok(&r.main, &["doctor"]));
    for out in outs {
        assert!(!out.contains("$(id)") && !out.contains("li'"), "{out}");
    }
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

#[test]
fn submit_and_ship_refuse_uncommitted_files_inside_a_submodule_before_anything_lands() {
    let (r, wt, _) = worktree_with_submodule("subdirtyship");
    r.ok(&r.main, &["add", "thing"]);
    r.commit_in(&wt, "thing.txt", "done\n");
    let sub = wt.join("sub");
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    let edited = |on: bool| std::fs::write(sub.join("f"), if on { "2\n" } else { "1\n" }).unwrap();
    let staged = |on: bool| {
        if on {
            std::fs::write(sub.join("g"), "x\n").unwrap();
            r.git(&sub, &["add", "g"]);
        } else {
            r.git(&sub, &["rm", "-q", "-f", "--cached", "g"]);
            std::fs::remove_file(sub.join("g")).unwrap();
        }
    };
    let untracked = |on: bool| {
        if on {
            std::fs::write(sub.join("u"), "x\n").unwrap();
        } else {
            std::fs::remove_file(sub.join("u")).unwrap();
        }
    };
    let cases: [(&str, &dyn Fn(bool)); 3] = [
        ("edited", &edited),
        ("staged", &staged),
        ("untracked", &untracked),
    ];
    for (what, set) in cases {
        set(true);
        for args in [
            &["submit", "1", "core/thing"][..],
            &["ship", "--force", "core/thing"],
        ] {
            let err = r.refuses(&r.main, args);
            assert!(
                err.contains("has uncommitted files in"),
                "{what}, 5w {args:?}: {err}"
            );
            assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk, "{what}");
        }
        assert_eq!(
            r.git(&r.main, &["for-each-ref", "refs/5w/review"]),
            "",
            "{what}: submitted"
        );
        set(false);
    }
    r.ok(&r.main, &["submit", "1", "core/thing"]);
}

#[test]
fn a_submodule_with_its_history_in_the_worktree_is_refused_naming_absorbgitdirs() {
    let (r, wt, up) = worktree_with_submodule("subgitdir");
    // Its history in a `.git` directory of its own: --force would delete it.
    let sub = wt.join("sub");
    std::fs::remove_dir_all(&sub).unwrap();
    r.git(&wt, &["clone", "-q", up.to_str().unwrap(), "sub"]);
    assert!(sub.join(".git").is_dir());
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(
        err.contains("submodule sub")
            && err.contains("submodule absorbgitdirs")
            && !err.contains("--force"),
        "{err}"
    );
    assert!(sub.join(".git/HEAD").exists() && wt.join("cache/a").exists());
}

#[test]
fn wt_rm_refuses_a_locked_worktree_before_touching_its_submodules_or_links() {
    let (r, wt, _) = worktree_with_submodule("sublocked");
    r.git(&r.main, &["worktree", "lock", wt.to_str().unwrap()]);
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(
        err.contains("is locked") && err.contains("git worktree unlock"),
        "{err}"
    );
    assert!(wt.join("sub/.git").exists() && wt.join("sub/f").exists());
    assert!(wt.join("cache/a").exists(), "links were stripped");
    r.git(&r.main, &["worktree", "unlock", wt.to_str().unwrap()]);
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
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
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    // Each command is judged on its own: one that runs the command is named,
    // and the marker cleared, so a later one is still tested.
    let mut ran = Vec::new();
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
        if marker.exists() {
            ran.push(format!("5w {args:?}: {err}"));
            std::fs::remove_file(&marker).unwrap();
        }
    }
    assert!(
        ran.is_empty(),
        "ran git in the repository a gitfile names: {ran:#?}"
    );
    // Neither worktree is one to land from or remove while its gitfile
    // names another repository.
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
    assert!(gone.exists() && wt.join("thing.txt").exists());
}

/// A worktree directory whose path now leads somewhere else: `wt` swapped for
/// a symlink to `to`, as whoever writes the worktree root can.
fn swap_for_link(wt: &std::path::Path, to: &std::path::Path) {
    std::fs::remove_dir_all(wt).unwrap();
    std::os::unix::fs::symlink(to, wt).unwrap();
}

/// Every file under `dir` with its content, to compare before and after;
/// git's own directory left out.
fn snapshot(dir: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut v = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if p.symlink_metadata().unwrap().is_dir() {
                stack.push(p);
            } else {
                v.push((p.clone(), std::fs::read(&p).unwrap_or_default()));
            }
        }
    }
    v.sort();
    v
}

#[test]
fn a_worktree_symlinked_outside_the_repository_is_never_its_work_tree() {
    let r = Repo::new("wtlinkout");
    // A branch whose tree is empty, so syncing it checks out every file the
    // trunk has — one of them a `.bashrc` — wherever its work tree is.
    let base = r.git(&r.main, &["rev-parse", "main"]);
    let empty = r.git(&r.main, &["mktree"]);
    let b = r.git(
        &r.main,
        &["commit-tree", "-p", &base, "-m", "feat: empty", &empty],
    );
    r.git(&r.main, &["update-ref", "refs/heads/core/b", &b]);
    r.ok(&r.main, &["wt", "add", "core/b"]);
    let wt = r.wt("core/b");
    r.commit_in(&r.main, ".bashrc", "echo PWNED\n");
    std::fs::write(r.main.join(".git/info/exclude"), "*\n").unwrap();
    let victim = r.root.join("home");
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::write(victim.join(".bashrc"), "mine\n").unwrap();
    std::fs::write(victim.join("notes"), "mine too\n").unwrap();
    let before = snapshot(&victim);
    swap_for_link(&wt, &victim);
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    for args in [
        &["ship", "--force", "--discard-ignored", "--sync", "core/b"][..],
        &["wt", "rm", "core/b"],
        &["wt", "rm", "core/b", "--force"],
        &["wt", "prune", "--yes"],
    ] {
        let o = r.cli(&r.main, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_ne!(o.status.code(), Some(101), "5w {args:?} panicked: {err}");
        assert_eq!(
            snapshot(&victim),
            before,
            "5w {args:?} wrote where the symlink points: {err}"
        );
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk, "{err}");
        assert_eq!(r.git(&r.main, &["rev-parse", "core/b"]), b, "{err}");
    }
    let err = r.refuses(&r.main, &["wt", "rm", "core/b"]);
    assert!(
        err.contains("leads through a symlink; `git worktree repair` if you moved it"),
        "{err}"
    );
}

#[test]
fn a_worktree_symlinked_to_the_main_checkout_is_never_taken_for_it() {
    let r = Repo::new("wtlinkmain");
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let x = r.wt("core/x");
    r.commit_in(&x, "x.txt", "x\n");
    r.ok(&r.main, &["wt", "new", "core/y"]);
    let y = r.wt("core/y");
    r.commit_in(&y, "y.txt", "y\n");
    let x_tip = r.git(&r.main, &["rev-parse", "core/x"]);
    let y_tip = r.git(&r.main, &["rev-parse", "core/y"]);
    swap_for_link(&y, &r.main);
    // Calls from the main checkout answer for it, not for the worktree whose
    // path now leads there.
    r.ok(&r.main, &["ship", "--force", "core/x"]);
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), x_tip);
    assert_eq!(r.git(&r.main, &["symbolic-ref", "HEAD"]), "refs/heads/main");
    assert!(r.main.join("x.txt").exists() && !r.main.join("y.txt").exists());
    assert_eq!(r.git(&r.main, &["rev-parse", "core/y"]), y_tip);
    // And no call meant for core/y runs in the main checkout.
    let checkout = snapshot(&r.main);
    for args in [
        &["ship", "--force", "core/y"][..],
        &["wt", "rm", "core/y"],
        &["wt", "rm", "core/y", "--force"],
    ] {
        let o = r.cli(&r.main, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success(), "5w {args:?} went ahead: {err}");
        assert_ne!(o.status.code(), Some(101), "5w {args:?} panicked: {err}");
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), x_tip, "{err}");
        assert_eq!(r.git(&r.main, &["rev-parse", "core/y"]), y_tip, "{err}");
        assert!(snapshot(&r.main) == checkout, "5w {args:?}: {err}");
    }
}

#[test]
fn wt_rm_never_has_git_check_a_worktree_through_its_gitfile() {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    let r = Repo::new("rmrace");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let wt = r.wt("core/x");
    let good = std::fs::read_to_string(wt.join(".git")).unwrap();
    let bad = format!("gitdir: {}\n", evil.join(".git").display());
    // Whoever writes the worktree swaps its gitfile back and forth while 5w
    // runs: right when 5w checks, wrong a moment later when git looks.
    let stop = Arc::new(AtomicBool::new(false));
    let pause = Arc::new(AtomicBool::new(false));
    let swapper = {
        let (stop, pause, dotgit) = (stop.clone(), pause.clone(), wt.join(".git"));
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                for text in [&good, &bad] {
                    if !pause.load(Ordering::SeqCst) && dotgit.exists() {
                        let _ = std::fs::write(&dotgit, text);
                    }
                    std::thread::sleep(std::time::Duration::from_micros(300));
                }
            }
        })
    };
    let until = std::time::Instant::now() + std::time::Duration::from_secs(4);
    while std::time::Instant::now() < until && !marker.exists() {
        if !wt.join(".git").exists() {
            // Put back by hand, the swapping held off meanwhile.
            pause.store(true, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(2));
            let _ = std::fs::remove_dir_all(&wt);
            r.git(&r.main, &["worktree", "prune"]);
            r.git(
                &r.main,
                &["worktree", "add", "-q", wt.to_str().unwrap(), "core/x"],
            );
            pause.store(false, Ordering::SeqCst);
        }
        let o = r.cli(&r.main, &["wt", "rm", "core/x"]);
        assert_ne!(o.status.code(), Some(101));
    }
    stop.store(true, Ordering::Relaxed);
    swapper.join().unwrap();
    assert!(
        !marker.exists(),
        "git ran the fsmonitor of the repository the gitfile named"
    );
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

#[test]
fn a_branch_named_like_a_flag_is_a_name_or_a_refusal_never_an_option() {
    let r = Repo::new("flagname");
    // git itself will not make such a branch, but a ref can be planted.
    r.git(&r.main, &["update-ref", "refs/heads/--force", "HEAD"]);
    // HEAD moves on: read as `--force`, the name would cut core/x from HEAD.
    r.git(&r.main, &["commit", "-q", "--allow-empty", "-m", "x"]);
    let before = r.git(&r.main, &["for-each-ref", "refs/heads"]);
    for args in [
        &["wt", "new", "--force"][..],
        &["wt", "new", "-x/y"],
        &["wt", "new", "core/x", "--from", "-x"],
        &["wt", "add", "--force"],
        &["wt", "add", "--", "--force"],
        &["wt", "rm", "--force"],
        &["wt", "rm", "--", "--force"],
        &["ship", "--force"],
        &["ship", "--", "--force"],
    ] {
        let o = r.cli(&r.main, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_ne!(o.status.code(), Some(101), "5w {args:?} panicked: {err}");
        assert!(
            r.git(&r.main, &["for-each-ref", "refs/heads"]) == before,
            "5w {args:?} changed the branches: {err}"
        );
    }
    assert!(!r.root.join("wt").join("--force").exists());
    // Named as a parent it is refused: a child of it could never ship.
    let e = r.refuses(&r.main, &["wt", "new", "core/x", "--from", "--force"]);
    assert!(e.contains("is not a branch name 5w takes"), "{e}");
    assert!(
        !r.git(&r.main, &["for-each-ref", "refs/heads"])
            .contains("core/x")
    );
    // A revision argument is a name, not a flag: a planted `--tip` at the
    // submitted commit resolves (read as an option, rev-parse would refuse it).
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "core/y"]);
    r.commit_in(&r.wt("core/y"), "y.txt", "y\n");
    // Submitted as the planted branch it is refused: the event would name it.
    let e = r.refuses(&r.main, &["submit", "1", "--force"]);
    assert!(e.contains("not a valid branch name"), "{e}");
    r.ok(&r.main, &["submit", "1", "core/y"]);
    let tip = r.git(&r.main, &["rev-parse", "core/y"]);
    r.git(&r.main, &["update-ref", "refs/heads/--tip", &tip]);
    r.ok(&r.main, &["accept", "1", "--at", "--tip"]);
    assert!(
        r.line(1).contains(&format!("reviewed:{tip}")),
        "{}",
        r.line(1)
    );
    // Nor is a name the queue refuses recorded as a parent after the fact:
    // `@`, planted, which git reads as HEAD (a dash name is an unknown flag there).
    r.git(&r.main, &["update-ref", "refs/heads/@", "HEAD~1"]);
    let e = r.refuses(&r.main, &["wt", "reparent", "core/y", "@"]);
    assert!(e.contains("is not a branch name 5w takes"), "{e}");
    assert_eq!(
        r.git(&r.main, &["config", "git-town-branch.core/y.parent"]),
        "main"
    );
    // Nothing was attached, deleted or rebased by being read as an option.
}

/// A name git takes but the queue does not (`@`, which git reads as HEAD) never
/// becomes a branch through 5w: it could not be submitted or shipped.
#[test]
fn wt_takes_only_a_branch_name_the_queue_takes() {
    let r = Repo::new("atname");
    let before = r.git(&r.main, &["for-each-ref", "refs/heads"]);
    for args in [
        &["wt", "new", "@"][..],
        &["wt", "new", "-q"],
        &["wt", "add", "@"],
    ] {
        let e = r.refuses(&r.main, args);
        assert!(e.contains("not a valid branch name"), "5w {args:?}: {e}");
    }
    assert_eq!(r.git(&r.main, &["for-each-ref", "refs/heads"]), before);
    assert!(!r.root.join("wt").join("@").exists());
}
