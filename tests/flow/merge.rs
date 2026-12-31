//! `5w wt merge`: branches tried together in a trial worktree, for a caller whose
//! git cannot write there.

use crate::common::*;
use crate::spawn::Command;
use std::path::{Path, PathBuf};

fn tip_of(r: &Repo, branch: &str) -> String {
    r.git(&r.main, &["rev-parse", &format!("refs/heads/{branch}")])
}

fn harden(r: &Repo) {
    allowlist(r, &[r.main.to_str().unwrap()]);
}

/// A hardened repository with the branches `w/a` and `w/b`, both changing
/// `README`, `w/c` with a file of its own, and the trial `trial/x` at the trunk.
fn trial(name: &str) -> (Repo, PathBuf) {
    let r = Repo::new(name);
    for (b, file) in [("w/a", "README"), ("w/b", "README"), ("w/c", "c")] {
        r.ok(&r.main, &["wt", "new", b]);
        r.commit_in(&r.wt(b), &format!("own-{}", &b[2..]), "own\n");
        r.commit_in(&r.wt(b), file, &format!("{b}\n"));
    }
    r.ok(&r.main, &["wt", "new", "trial/x"]);
    harden(&r);
    let wt = r.wt("trial/x");
    (r, wt)
}

const INTO: [&str; 4] = ["wt", "merge", "--into", "trial/x"];

fn into<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    INTO.iter().chain(rest).copied().collect()
}

/// `trial`, with `w/a` merged and `w/b` stopped at the conflict, `w/c` left.
fn stopped(name: &str) -> (Repo, PathBuf) {
    let (r, wt) = trial(name);
    let err = r.refuses(&r.main, &into(&["w/a", "w/b", "w/c"]));
    assert!(
        err.contains("w/b into trial/x stopped in conflict: README; edit them in")
            && err.contains("`5w wt merge --into trial/x --continue`")
            && err.contains("`5w wt merge --into trial/x --abort`")
            && err.contains("trial/x holds w/a")
            && err.contains("then `5w wt merge --into trial/x w/c`"),
        "{err}"
    );
    assert_eq!(err.trim().lines().count(), 1, "{err}");
    (r, wt)
}

fn parents(r: &Repo, wt: &Path) -> Vec<String> {
    let l = r.git(wt, &["log", "-1", "--format=%P"]);
    l.split(' ').map(String::from).collect()
}

#[test]
fn wt_merge_merges_branches_into_a_trial_where_its_git_directory_is_read_only() {
    let (r, wt) = trial("merge-clean");
    let before = tip_of(&r, "trial/x");
    let others = ["main", "w/a", "w/c"].map(|b| tip_of(&r, b));
    {
        let _ro = [
            ReadOnly::new(r.main.join(".git/worktrees/trial-x")),
            ReadOnly::new(r.main.join(".git/worktrees")),
        ];
        assert!(!git_may_conflict(&r, &wt, &["merge", "--no-ff", "w/a"]));
        let err = r.refuses(&r.main, &into(&["w/a", "w/c"]));
        assert!(
            err.contains("cannot be written")
                && err.contains("run `5w wt merge --into trial/x w/a w/c` where it can be"),
            "{err}"
        );
    }
    assert_eq!(tip_of(&r, "trial/x"), before);
    let out = r.ok(&r.main, &into(&["w/a", "w/c"]));
    let now = tip_of(&r, "trial/x");
    assert!(
        out.contains("trial/x holds w/a, w/c") && out.contains(&now[..12]),
        "{out}"
    );
    assert_eq!(out.trim().lines().count(), 1, "{out}");
    assert_eq!(parents(&r, &wt)[1], tip_of(&r, "w/c"));
    assert_eq!(
        r.git(&wt, &["log", "--first-parent", "-2", "--format=%s"]),
        "Merge branch 'w/c' into trial/x\nMerge branch 'w/a' into trial/x"
    );
    assert_eq!(r.git(&wt, &["show", "HEAD:README"]), "w/a");
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    assert_eq!(["main", "w/a", "w/c"].map(|b| tip_of(&r, b)), others);
    // Again, from inside: nothing to do.
    r.ok(&wt, &["wt", "merge", "w/a", "w/c"]);
    assert_eq!(tip_of(&r, "trial/x"), now);
}

#[test]
fn wt_merge_stops_at_a_conflict_and_continue_takes_the_resolution() {
    let (r, wt) = stopped("merge-conflict");
    let held = tip_of(&r, "trial/x");
    for args in [
        into(&["w/c"]),
        vec!["wt", "unstage", "trial/x"],
        vec!["commit", "trial/x", "-m", "m", "--all"],
    ] {
        let err = r.refuses(&r.main, &args);
        assert!(
            err.contains("middle of a merge") && err.contains("--into trial/x --continue`"),
            "{args:?}: {err}"
        );
    }
    let err = r.refuses(&wt, &["wt", "merge", "--continue"]);
    assert!(
        err.contains("README still holds the conflict's markers"),
        "{err}"
    );
    std::fs::write(wt.join("README"), "both\n").unwrap();
    std::fs::write(wt.join("extra"), "e\n").unwrap();
    let out = r.ok(&r.main, &into(&["--continue"]));
    assert!(out.contains("w/b"), "{out}");
    assert_eq!(parents(&r, &wt), [held, tip_of(&r, "w/b")]);
    assert_eq!(
        r.git(&wt, &["log", "-1", "--format=%B"]),
        "Merge branch 'w/b' into trial/x"
    );
    for (f, text) in [("README", "both"), ("extra", "e"), ("own-b", "own")] {
        assert_eq!(r.git(&wt, &["show", &format!("HEAD:{f}")]), text);
    }
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    let err = r.refuses(&wt, &["wt", "merge", "--continue"]);
    assert!(err.contains("no merge is under way on trial/x"), "{err}");
    r.ok(&wt, &["wt", "merge", "w/c"]);
}

#[test]
fn wt_merge_abort_drops_the_merge_that_stopped_and_its_edits() {
    let (r, wt) = stopped("merge-abort");
    let held = tip_of(&r, "trial/x");
    std::fs::write(wt.join("README"), "half\n").unwrap();
    // A file merged cleanly and edited since: `git merge --abort` refuses this.
    std::fs::write(wt.join("own-b"), "edited\n").unwrap();
    let out = r.ok(&r.main, &into(&["--abort"]));
    assert!(out.contains(&held[..12]), "{out}");
    assert_eq!(tip_of(&r, "trial/x"), held);
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    assert_eq!(r.git(&wt, &["show", "HEAD:README"]), "w/a");
    assert!(!wt.join("own-b").exists());
    let err = r.refuses(&wt, &["wt", "merge", "--abort"]);
    assert!(err.contains("no merge is under way"), "{err}");
}

#[test]
fn wt_merge_acts_only_on_a_trial_branch_no_task_names() {
    let (r, wt) = trial("merge-where");
    r.ok(&r.main, &["add", "code"]);
    r.ok(&r.main, &["submit", "1", "w/a"]);
    let tips = || ["main", "w/a", "w/b", "w/c", "trial/x"].map(|b| tip_of(&r, b));
    let before = tips();
    for (cwd, args) in [
        (&r.main, vec!["wt", "merge", "w/c"]),
        (&r.main, vec!["wt", "merge", "--into", "main", "w/c"]),
        (&r.main, vec!["wt", "merge", "--into", "w/a", "w/c"]),
        (&r.wt("w/b"), vec!["wt", "merge", "w/c"]),
        (&r.wt("w/b"), vec!["wt", "merge", "--abort"]),
    ] {
        let err = r.refuses(cwd, &args);
        assert!(err.contains("no trial branch"), "{args:?}: {err}");
    }
    // One an open task would be given, and one it was submitted as.
    r.ok(&r.main, &["add", "tried", "@trial"]);
    r.ok(&r.main, &["wt", "new", "trial/task-2"]);
    let err = r.refuses(&r.main, &["wt", "merge", "--into", "trial/task-2", "w/c"]);
    assert!(err.contains("is #2's branch"), "{err}");
    r.commit_in(&wt, "own-x", "x\n");
    r.ok(&r.main, &["add", "more"]);
    r.ok(&r.main, &["submit", "3", "trial/x"]);
    for step in ["submitted", "accepted"] {
        let err = r.refuses(&wt, &["wt", "merge", "w/c"]);
        assert!(err.contains("trial/x is #3's branch"), "{step}: {err}");
        if step == "submitted" {
            r.ok(&r.main, &["accept", "3"]);
        }
    }
    assert_eq!(tips()[1..4], before[1..4]);
    // In the primary checkout, a trial's name changes nothing.
    r.git(&r.main, &["switch", "-q", "-c", "trial/primary"]);
    let err = r.refuses(&r.main, &["wt", "merge", "w/c"]);
    assert!(err.contains("is the primary checkout"), "{err}");
}

#[test]
fn wt_merge_continue_refuses_a_branch_a_task_took_meanwhile_and_abort_does_not() {
    let (r, wt) = stopped("merge-taken");
    let held = tip_of(&r, "trial/x");
    r.ok(&r.main, &["add", "tried"]);
    r.ok(&r.main, &["set", "1", "branch", "trial/x"]);
    std::fs::write(wt.join("README"), "both\n").unwrap();
    let err = r.refuses(&wt, &["wt", "merge", "--continue"]);
    assert!(err.contains("trial/x is #1's branch"), "{err}");
    r.ok(&wt, &["wt", "merge", "--abort"]);
    assert_eq!(tip_of(&r, "trial/x"), held);
}

#[test]
fn wt_merge_refuses_bad_arguments_a_dirty_worktree_and_unhardened_runs_no_git() {
    let (r, wt) = trial("merge-args");
    let before = tip_of(&r, "trial/x");
    for (args, says) in [
        (into(&[]), "usage: 5w wt merge"),
        (into(&["w/a", "--continue"]), "usage: 5w wt merge"),
        (into(&["--abort", "--continue"]), "usage: 5w wt merge"),
        (into(&["-X", "ours", "w/a"]), "unknown flag -X"),
        (into(&["w/a", "none"]), "no branch none"),
        (into(&["trial/x"]), "no branch trial/x to merge"),
        (into(&["w/a~1"]), "no branch w/a~1"),
        (into(&["--continue"]), "no merge is under way"),
    ] {
        let err = r.refuses(&r.main, &args);
        assert!(err.contains(says), "{args:?}: {err}");
    }
    std::fs::write(wt.join("loose"), "l\n").unwrap();
    let err = r.refuses(&wt, &["wt", "merge", "w/a"]);
    assert!(
        err.contains("has uncommitted files in") && err.contains(": loose;"),
        "{err}"
    );
    std::fs::remove_file(wt.join("loose")).unwrap();
    std::fs::remove_file(r.root.join("config/5w/repos")).unwrap();
    let (path, log) = recording_git(&r.root);
    for args in [&["wt", "merge", "w/a"][..], &["wt", "merge", "--abort"]] {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&wt);
        env(&mut c, &r.root);
        c.env("PATH", &path);
        let err = refusal(&c.output().unwrap(), args);
        assert!(err.contains("5w wt merge runs only hardened"), "{err}");
    }
    assert_eq!(std::fs::read_to_string(&log).unwrap_or_default(), "");
    assert_eq!(tip_of(&r, "trial/x"), before);
}

/// A script that leaves the returned marker when anything runs it.
fn tripwire(r: &Repo, name: &str) -> (String, PathBuf) {
    let marker = r.root.join(format!("ran-{name}"));
    let script = r.root.join(format!("{name}.sh"));
    write_script(
        &script,
        &format!("#!/bin/sh\ntouch '{}'\n", marker.display()),
    );
    (script.display().to_string(), marker)
}

#[test]
fn wt_merge_runs_nothing_git_config_names() {
    let (r, wt) = trial("merge-shut");
    let config = |k: &str, v: &str| r.git(&r.main, &["config", k, v]);
    let mut markers = Vec::new();
    for (name, key) in [
        ("editor", "core.editor"),
        ("fsmonitor", "core.fsmonitor"),
        ("extdiff", "diff.external"),
        ("textconv", "diff.d.textconv"),
        ("mergedefault", "merge.n.driver"),
        ("clean", "filter.f.clean"),
        ("smudge", "filter.f.smudge"),
        ("process", "filter.f.process"),
        ("gpg", "gpg.program"),
    ] {
        let (script, marker) = tripwire(&r, name);
        config(key, &script);
        markers.push(marker);
    }
    // A strategy is a program, git-merge-<name>, found on the PATH.
    let bin = r.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let ran = r.root.join("ran-strategy");
    write_script(
        &bin.join("git-merge-evil"),
        &format!("#!/bin/sh\ntouch '{}'\nexit 1\n", ran.display()),
    );
    markers.push(ran);
    config("pull.twohead", "evil");
    config("branch.trial/x.mergeOptions", "-s evil --squash -S");
    config("merge.default", "n");
    config("merge.verifySignatures", "true");
    config("merge.renormalize", "true");
    config("merge.autoStash", "true");
    config("merge.ff", "only");
    config("merge.stat", "true");
    std::fs::create_dir_all(r.main.join(".git/info")).unwrap();
    std::fs::write(r.main.join(".git/info/attributes"), "* diff=d\n").unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let run = |args: &[&str]| {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        c.env("PATH", &path);
        c.output().unwrap()
    };
    for m in &markers {
        let _ = std::fs::remove_file(m);
    }
    let quiet = |when: &str| {
        for m in &markers {
            assert!(!m.exists(), "{} ran {when}", m.display());
        }
    };
    // `w/c` names the diff driver in its own attributes too.
    r.git(&r.main, &["config", "core.fsmonitor", "false"]);
    r.commit_in(&r.wt("w/c"), ".gitattributes", "* diff=d\n");
    for m in &markers {
        let _ = std::fs::remove_file(m);
    }
    let (script, _) = tripwire(&r, "fsmonitor");
    config("core.fsmonitor", &script);
    config("rerere.enabled", "true");
    let rerere = r.main.join(".git/rr-cache");
    assert!(!rerere.exists());
    let args = into(&["w/c", "w/a", "w/b"]);
    let err = refusal(&run(&args), &args);
    assert!(err.contains("in conflict: README"), "{err}");
    quiet("merging");
    let args = into(&["--abort"]);
    assert!(run(&args).status.success());
    quiet("aborting");
    let args = into(&["w/b"]);
    refusal(&run(&args), &args);
    std::fs::write(wt.join("README"), "both\n").unwrap();
    let o = run(&into(&["--continue"]));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    quiet("under --continue");
    config("core.fsmonitor", "false");
    assert_eq!(parents(&r, &wt).len(), 2);
    assert!(!rerere.exists());
    // A hook, a signature or a driver is the owner's to run, never passed over.
    let before = tip_of(&r, "trial/x");
    r.commit_in(&r.wt("w/c"), "later", "l\n");
    let attributes = r.main.join(".git/info/attributes");
    for hook in ["pre-merge-commit", "post-merge", "commit-msg"] {
        let at = r.main.join(".git/hooks").join(hook);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        write_script(&at, "#!/bin/sh\nexit 0\n");
        let err = r.refuses(&r.main, &into(&["w/c"]));
        assert!(err.contains(&format!("the {hook} hook")), "{err}");
        std::fs::remove_file(&at).unwrap();
    }
    for attr in ["merge=n", "filter=f"] {
        std::fs::write(&attributes, format!("README {attr}\n")).unwrap();
        let err = r.refuses(&r.main, &into(&["w/c"]));
        assert!(err.contains(&format!("has {attr}")), "{err}");
    }
    std::fs::remove_file(&attributes).unwrap();
    config("commit.gpgsign", "true");
    let err = r.refuses(&r.main, &into(&["w/c"]));
    assert!(err.contains("commit.gpgsign"), "{err}");
    assert_eq!(tip_of(&r, "trial/x"), before);
}

#[test]
fn wt_merge_meets_a_driver_only_the_branch_names_with_a_conflict() {
    let r = Repo::new("merge-driver");
    r.commit_in(&r.main, "f", "1\n2\n3\n4\n5\n6\n7\n8\n9\n");
    r.ok(&r.main, &["wt", "new", "w/a"]);
    r.commit_in(&r.wt("w/a"), "f", "one\n2\n3\n4\n5\n6\n7\n8\n9\n");
    r.commit_in(&r.wt("w/a"), ".gitattributes", "f merge=m\n");
    r.ok(&r.main, &["wt", "new", "w/b"]);
    r.commit_in(&r.wt("w/b"), "f", "1\n2\n3\n4\n5\n6\n7\n8\nnine\n");
    r.ok(&r.main, &["wt", "new", "trial/x"]);
    let (script, marker) = tripwire(&r, "merge");
    r.git(&r.main, &["config", "merge.m.driver", &script]);
    harden(&r);
    let err = r.refuses(&r.main, &into(&["w/a", "w/b"]));
    assert!(err.contains("in conflict: f;"), "{err}");
    let err = r.refuses(&r.main, &into(&["--continue"]));
    assert!(err.contains("f has merge=m"), "{err}");
    assert!(!marker.exists());
    r.ok(&r.main, &into(&["--abort"]));
}

#[test]
fn wt_merge_continue_reads_no_file_outside_the_worktree() {
    let (r, wt) = stopped("merge-escape");
    let secret = r.root.join("secret");
    std::fs::write(&secret, "s3cret\n").unwrap();
    let readme = wt.join("README");
    std::fs::remove_file(&readme).unwrap();
    std::os::unix::fs::symlink(&secret, &readme).unwrap();
    let args = ["wt", "merge", "--continue"];
    let err = r.refuses(&wt, &args);
    assert!(err.contains("points outside the worktree"), "{err}");
    std::fs::remove_file(&readme).unwrap();
    mkfifo(&readme);
    let err = refusal(&r.cli_within(20, &wt, &args), &args);
    assert!(err.contains("README is not a regular file"), "{err}");
    std::fs::remove_file(&readme).unwrap();
    let marker = fsmonitor_repo(&r, &wt.join("nested"));
    std::fs::write(&readme, "both\n").unwrap();
    let err = r.refuses(&wt, &args);
    assert!(err.contains("nested/ is a repository inside"), "{err}");
    assert!(!marker.exists(), "git ran in the nested repository");
    std::fs::remove_dir_all(wt.join("nested")).unwrap();
    r.ok(&wt, &args);
}

#[test]
fn wt_merge_leaves_to_the_owner_a_merge_that_is_not_its_own() {
    let (r, wt) = trial("merge-theirs");
    // Two at once, held open; and one with a stash put aside.
    r.git(&wt, &["merge", "-q", "--no-commit", "w/a", "w/c"]);
    for step in ["--continue", "--abort"] {
        let err = r.refuses(&wt, &["wt", "merge", step]);
        assert!(err.contains("the owner finishes or aborts it"), "{err}");
    }
    r.git(&wt, &["merge", "--abort"]);
    r.git(&wt, &["merge", "-q", "w/a"]);
    std::fs::write(wt.join("own-a"), "dirt\n").unwrap();
    assert!(!git_may_conflict(&r, &wt, &["merge", "--autostash", "w/b"]));
    for step in ["--continue", "--abort"] {
        let err = r.refuses(&wt, &["wt", "merge", step]);
        assert!(err.contains("the owner finishes or aborts it"), "{err}");
    }
}

#[test]
fn wt_merge_refuses_over_a_file_in_the_way_and_criss_crossed_histories() {
    use std::os::unix::fs::PermissionsExt;
    let (r, wt) = trial("merge-refused");
    let before = tip_of(&r, "trial/x");
    // A sandbox's placeholder, which the check for loose files passes over.
    r.commit_in(&r.wt("w/c"), ".mcp.json", "{}\n");
    let stub = wt.join(".mcp.json");
    std::fs::write(&stub, "").unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o444)).unwrap();
    let err = r.refuses(&wt, &["wt", "merge", "w/c"]);
    assert!(
        err.contains("w/c was not merged into trial/x") && err.contains(".mcp.json"),
        "{err}"
    );
    assert_eq!(tip_of(&r, "trial/x"), before);
    std::fs::remove_file(&stub).unwrap();
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    // `w/a` and the trial each hold the other's earlier commit, by a merge.
    r.ok(&wt, &["wt", "merge", "w/c"]);
    let (a, c) = (r.wt("w/a"), tip_of(&r, "w/c"));
    let a0 = tip_of(&r, "w/a");
    r.git(&a, &["merge", "-q", "-m", "m", &c]);
    r.git(&wt, &["merge", "-q", "-m", "m", &a0]);
    r.commit_in(&a, "late", "l\n");
    let err = r.refuses(&wt, &["wt", "merge", "w/a"]);
    assert!(err.contains("more than one merge base"), "{err}");
}

#[test]
fn wt_merge_never_runs_git_in_the_repository_a_submodule_gitfile_names() {
    let (r, wt, _) = crate::wt::submodule_checked_out("merge-sub", "trial/x");
    r.ok(&r.main, &["wt", "new", "w/a", "--from", "main"]);
    r.commit_in(&r.wt("w/a"), "a", "a\n");
    harden(&r);
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let dotgit = wt.join("sub/.git");
    let kept = std::fs::read(&dotgit).unwrap();
    let text = format!("gitdir: {}\n", evil.join(".git").display());
    std::fs::write(&dotgit, text).unwrap();
    let before = tip_of(&r, "trial/x");
    let err = r.refuses(&r.main, &into(&["w/a"]));
    assert!(err.contains("sub"), "{err}");
    assert_eq!(tip_of(&r, "trial/x"), before);
    assert!(!marker.exists(), "git ran in the submodule");
    std::fs::write(&dotgit, kept).unwrap();
    r.ok(&r.main, &into(&["w/a"]));
    assert!(!marker.exists());
}

#[test]
fn wt_merge_continue_knows_the_markers_of_a_merge_begun_by_hand() {
    let (r, wt) = trial("merge-hand");
    r.ok(&r.main, &into(&["w/a"]));
    assert!(!git_may_conflict(&r, &wt, &["merge", "w/b"]));
    let err = r.refuses(&wt, &["wt", "merge", "--continue"]);
    assert!(err.contains("still holds the conflict's markers"), "{err}");
    std::fs::write(wt.join("README"), "both\n").unwrap();
    r.ok(&wt, &["wt", "merge", "--continue"]);
    // A run killed between the commit and the end of git's state.
    let now = tip_of(&r, "trial/x");
    let state = r.main.join(".git/worktrees/trial-x/MERGE_HEAD");
    std::fs::write(&state, format!("{}\n", tip_of(&r, "w/b"))).unwrap();
    let err = r.refuses(&wt, &["wt", "merge", "--abort"]);
    assert!(
        err.contains("holds that merge already")
            && err.contains("`5w wt merge --into trial/x --continue` ends it")
            && !err.contains("--abort"),
        "{err}"
    );
    r.ok(&wt, &["wt", "merge", "--continue"]);
    assert!(!state.exists());
    assert_eq!(tip_of(&r, "trial/x"), now);
}

#[test]
fn wt_merge_goes_on_after_a_branch_that_moves_a_submodule() {
    let (r, wt, up) = crate::wt::submodule_checked_out("merge-subbump", "trial/x");
    r.commit_in(&up, "f", "2\n");
    let next = r.git(&up, &["rev-parse", "HEAD"]);
    r.ok(&r.main, &["wt", "new", "w/a", "--from", "main"]);
    let a = r.wt("w/a");
    let entry = format!("160000,{next},sub");
    r.git(&a, &["update-index", "--cacheinfo", &entry]);
    r.git(&a, &["commit", "-qm", "bump"]);
    r.ok(&r.main, &["wt", "new", "w/b", "--from", "main"]);
    r.commit_in(&r.wt("w/b"), "b", "b\n");
    harden(&r);
    r.ok(&r.main, &into(&["w/a"]));
    assert!(r.git(&wt, &["status", "--porcelain"]).contains("M sub"));
    r.ok(&r.main, &into(&["w/b"]));
    assert!(r.git(&wt, &["ls-files", "-s", "sub"]).contains(&next));
}
