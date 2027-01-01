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

/// A plain file at `.git/config.lock` is a lock another git holds, or left behind: git
/// will not take the lock, so the config cannot be written either, and the line says
/// what holds it rather than that the git directory is read-only.
#[test]
fn a_stale_config_lock_is_named_as_a_lock_and_refuses_wt_setup_before_its_hook() {
    let r = Repo::new("stalelock");
    let lock = r.main.join(".git/config.lock");
    std::fs::write(&lock, "").unwrap();
    let held = format!(
        "{} exists — another git process holds the config lock",
        lock.display()
    );
    let err = r.refuses(&r.main, &["wt", "setup"]);
    assert!(
        err.contains(&held)
            && err.contains("run `5w wt setup` once it is gone, or `rm ")
            && err.contains("` if it is stale (no git process running)"),
        "{err}"
    );
    assert!(!r.main.join(".git/hooks/pre-commit").exists());
    let out = r.ok(&r.main, &["wt", "new", "s/a"]);
    assert!(
        out.contains(&format!(
            "s/a's parent not recorded: {held}; run `5w wt reparent s/a main` once it is gone"
        )),
        "{out}"
    );
    let err = r.refuses(&r.main, &["wt", "reparent", "s/a", "main"]);
    assert!(err.contains(&held) && err.contains("`rm "), "{err}");
    let out = r.ok(&r.main, &["doctor"]);
    assert!(out.contains(&held) && out.contains("`rm "), "{out}");
    std::fs::remove_file(&lock).unwrap();
    r.ok(&r.main, &["wt", "reparent", "s/a", "main"]);
    r.ok(&r.main, &["wt", "setup"]);
    let out = r.ok(&r.main, &["doctor"]);
    assert!(!out.contains("config.lock"), "{out}");
}

/// An empty `.git/config.lock` with no write bit is no lock of git's, which its owner can
/// write: it is what a sandbox made on the disk to mount over, there while its session
/// runs. Waiting for a git process does not help, and removing it is never the advice.
#[test]
fn a_sandboxs_config_lock_placeholder_is_not_called_a_lock_to_wait_for_or_remove() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("placeholder");
    let lock = r.main.join(".git/config.lock");
    let mode = |m| std::fs::set_permissions(&lock, PermissionsExt::from_mode(m)).unwrap();
    std::fs::write(&lock, "").unwrap();
    mode(0o444);
    let named = format!(
        "{} is a sandbox's placeholder, not git's lock",
        lock.display()
    );
    let right = |out: &str, cmd: &str| {
        assert!(
            out.contains(&named)
                && out.contains(&format!(
                    "run `{cmd}` once no sandboxed session runs in this repository"
                ))
                && !out.contains("another git process")
                && !out.contains("`rm "),
            "{out}"
        );
    };
    let out = r.ok(&r.main, &["wt", "new", "s/a"]);
    assert!(out.contains("s/a's parent not recorded: "), "{out}");
    right(&out, "5w wt reparent s/a main");
    right(
        &r.refuses(&r.main, &["wt", "reparent", "s/a", "main"]),
        "5w wt reparent s/a main",
    );
    right(&r.refuses(&r.main, &["wt", "setup"]), "5w wt setup");
    let out = r.ok(&r.main, &["doctor"]);
    assert!(
        out.contains(&named)
            && out.contains("once no sandboxed session runs in this repository")
            && !out.contains("another git process")
            && !out.contains("`rm "),
        "{out}"
    );
    assert!(lock.exists());

    // Read-only, but with something in it: git's own, or nobody knows whose.
    mode(0o644);
    std::fs::write(&lock, "[core]\n").unwrap();
    mode(0o444);
    let err = r.refuses(&r.main, &["wt", "setup"]);
    assert!(err.contains("another git process holds"), "{err}");

    std::fs::remove_file(&lock).unwrap();
    r.ok(&r.main, &["wt", "reparent", "s/a", "main"]);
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

/// A read-only mount makes every directory under `.git/worktrees` read-only
/// too: the run still refuses for `.git/worktrees`, and does not read each
/// worktree's own directory as that branch's alone and keep them all.
#[test]
fn wt_prune_refuses_when_git_worktrees_and_each_directory_in_it_are_read_only() {
    let r = Repo::new("rowtprunesub");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.ok(&r.main, &["wt", "new", "s/b"]);
    let (a, b) = (r.wt("s/a"), r.wt("s/b"));
    let dirs = r.main.join(".git/worktrees");
    let ro = (
        ReadOnly::new(dirs.join("s-a")),
        ReadOnly::new(dirs.join("s-b")),
        worktrees_read_only(&r),
    );
    let err = r.refuses(&r.main, &["wt", "prune", "--yes"]);
    is_read_only_refusal(&err);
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

/// A worktree holding `sub/deep/f`, committed, whose `sub/deep` can be made read-only.
fn worktree_with_a_subdirectory(name: &str) -> (Repo, std::path::PathBuf) {
    let r = Repo::new(name);
    // Committed on the trunk, so the branch holds nothing of its own to prune.
    std::fs::create_dir_all(r.main.join("sub/deep")).unwrap();
    r.commit_in(&r.main, "sub/deep/f", "f\n");
    r.commit_in(&r.main, "top", "t\n");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let wt = r.wt("s/a");
    (r, wt)
}

#[test]
fn wt_rm_refuses_a_read_only_subdirectory_before_deleting_anything() {
    let (r, wt) = worktree_with_a_subdirectory("rosubrm");
    let ro = ReadOnly::new(wt.join("sub/deep"));
    let err = r.refuses(&r.main, &["wt", "rm", "s/a"]);
    assert!(
        err.contains("sub/deep") && err.contains("cannot be changed"),
        "{err}"
    );
    assert!(wt.join("top").exists() && wt.join("sub/deep/f").exists());
    assert!(r.git(&r.main, &["worktree", "list"]).contains("s/a"));
    drop(ro);
    r.ok(&r.main, &["wt", "rm", "s/a"]);
    assert!(!wt.exists());
}

#[test]
fn wt_prune_keeps_a_worktree_holding_a_read_only_subdirectory() {
    let (r, wt) = worktree_with_a_subdirectory("rosubprune");
    let ro = ReadOnly::new(wt.join("sub/deep"));
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(
        out.contains("kept s/a") && out.contains("sub/deep") && out.contains("cannot be changed"),
        "{out}"
    );
    assert!(wt.join("top").exists() && wt.join("sub/deep/f").exists());
    assert_ne!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
    drop(ro);
    r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(!wt.exists());
}

/// An embedded repository's own `.git` is deleted with the worktree: a read-only
/// directory in it stops the removal as surely as one outside.
#[test]
fn wt_rm_refuses_a_read_only_directory_inside_an_embedded_repository() {
    let (r, wt) = worktree_with_a_subdirectory("roemb");
    let emb = wt.join("emb");
    std::fs::create_dir_all(&emb).unwrap();
    r.git(&emb, &["init", "-q", "-b", "main"]);
    r.commit_in(&emb, "f", "f\n");
    let ro = ReadOnly::new(emb.join(".git/objects"));
    let err = r.refuses(&r.main, &["wt", "rm", "s/a", "--force"]);
    assert!(err.contains("emb/.git/objects"), "{err}");
    assert!(wt.join("top").exists() && emb.join("f").exists());
    assert!(r.git(&r.main, &["worktree", "list"]).contains("s/a"));
    drop(ro);
    r.ok(&r.main, &["wt", "rm", "s/a", "--force"]);
    assert!(!wt.exists());
}

/// An empty directory goes through its parent, so its mode does not matter; one
/// that cannot be listed is refused, as what is in it is unknown.
#[test]
fn wt_rm_allows_an_empty_read_only_directory_and_refuses_an_unreadable_one() {
    use std::os::unix::fs::PermissionsExt;
    let (r, wt) = worktree_with_a_subdirectory("roempty");
    let empty = wt.join("empty");
    std::fs::create_dir(&empty).unwrap();
    std::fs::set_permissions(&empty, std::fs::Permissions::from_mode(0o555)).unwrap();
    let unreadable = wt.join("sub/deep");
    let ro = ReadOnly::new(unreadable.clone());
    std::fs::set_permissions(&unreadable, std::fs::Permissions::from_mode(0o333)).unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", "s/a", "--force"]);
    assert!(
        err.contains("sub/deep cannot be listed") && !err.contains("s-a/empty"),
        "{err}"
    );
    assert!(wt.join("top").exists());
    drop(ro);
    r.ok(&r.main, &["wt", "rm", "s/a", "--force"]);
    assert!(!wt.exists());
}

/// A dangling symlink where the worktree goes: `git worktree add` fails, and
/// the branch `wt new` made for it goes too.
#[test]
fn wt_new_that_cannot_add_its_worktree_leaves_no_branch() {
    let r = Repo::new("newnobranch");
    let dir = r.root.join("wt/s-a");
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(r.root.join("nowhere"), &dir).unwrap();
    let out = r.fails(&r.main, &["wt", "new", "s/a"]);
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/a"]), "", "{out}");
    let config = std::fs::read_to_string(r.main.join(".git/config")).unwrap();
    assert!(!config.contains("s/a"), "{config}");
}

/// A file where the worktree root goes: refused before the branch is made.
#[test]
fn wt_new_with_a_file_at_the_worktree_root_makes_no_branch() {
    let r = Repo::new("newrootfile");
    std::fs::write(r.root.join("wt"), "in the way\n").unwrap();
    r.fails(&r.main, &["wt", "new", "s/a"]);
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
}

/// Git reports a post-checkout hook's failure once the worktree is whole: its
/// branch and lineage stay, and the refusal says the worktree is there.
#[test]
fn wt_new_whose_post_checkout_hook_fails_keeps_the_branch_and_worktree() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("newhookfails");
    let hook = r.main.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 2\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = r.refuses(&r.main, &["wt", "new", "s/a"]);
    assert!(err.contains("are there all the same"), "{err}");
    let wt = r.wt("s/a");
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    assert_eq!(
        r.git(&wt, &["rev-parse", "HEAD"]),
        r.git(&r.main, &["rev-parse", "main"])
    );
    let key = "git-town-branch.s/a.parent";
    assert_eq!(r.git(&r.main, &["config", key]), "main");
    r.ok(&r.main, &["wt", "link", "s/a"]);
}

/// The same where the worktree root is a symlink: git names the real path.
#[test]
fn wt_new_whose_hook_fails_says_so_under_a_symlinked_root_too() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("newhooklink");
    let real = r.root.join("real-wt");
    std::fs::create_dir_all(&real).unwrap();
    std::os::unix::fs::symlink(&real, r.root.join("wt")).unwrap();
    let hook = r.main.join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 2\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = r.refuses(&r.main, &["wt", "new", "s/a"]);
    assert!(err.contains("are there all the same"), "{err}");
}

/// Make `s/a`, then delete its worktree directory, ref and lineage by hand: git
/// keeps the record. The path it names.
fn deleted_by_hand(r: &Repo) -> std::path::PathBuf {
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let wt = r.wt("s/a");
    std::fs::remove_dir_all(&wt).unwrap();
    r.git(&r.main, &["update-ref", "-d", "refs/heads/s/a"]);
    r.git(
        &r.main,
        &["config", "--remove-section", "git-town-branch.s/a"],
    );
    wt
}

/// Git still has the record of a worktree whose directory and branch were
/// deleted by hand: nothing is there to keep, so the branch goes again.
#[test]
fn wt_new_over_the_record_of_a_deleted_worktree_leaves_no_branch() {
    let r = Repo::new("newstale");
    let wt = deleted_by_hand(&r);
    let err = r.fails(&r.main, &["wt", "new", "s/a"]);
    assert!(!err.contains("all the same"), "{err}");
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
    let config = std::fs::read_to_string(r.main.join(".git/config")).unwrap();
    assert!(!config.contains("s/a"), "{config}");
    r.git(&r.main, &["worktree", "remove", wt.to_str().unwrap()]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
}

/// The record names a path under an earlier worktree root, gone alone or with that
/// root: it keeps the new branch no more than one at the new path would, and the
/// refusal names what clears it.
#[test]
fn wt_new_over_a_deleted_worktree_under_another_root_leaves_no_branch() {
    for (name, root_too) in [("newstaleroot", false), ("newstalerootgone", true)] {
        let r = Repo::new(name);
        let old = deleted_by_hand(&r);
        if root_too {
            std::fs::remove_dir(r.root.join("wt")).unwrap();
        }
        let args = ["wt", "new", "s/a"];
        let run = || {
            let mut c = Command::new(bin5w());
            c.args(args).current_dir(&r.main);
            env(&mut c, &r.root);
            c.env("FIVEW_WT_ROOT", r.root.join("wt2")).output().unwrap()
        };
        let err = refusal(&run(), &args);
        assert!(!err.contains("is checked out in"), "{err}");
        assert_eq!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
        let config = std::fs::read_to_string(r.main.join(".git/config")).unwrap();
        assert!(!config.contains("s/a"), "{config}");
        assert!(
            err.contains(&format!("`git worktree remove {}`", old.display()))
                && err.contains("`git worktree repair <its new path>`"),
            "{err}"
        );
        r.git(&r.main, &["worktree", "remove", old.to_str().unwrap()]);
        assert!(run().status.success());
    }
}

/// A symlink to nothing where the deleted worktree was is not the worktree.
#[test]
fn wt_new_over_a_record_with_a_dangling_symlink_at_its_path_leaves_no_branch() {
    let r = Repo::new("newstalelink");
    let wt = deleted_by_hand(&r);
    std::os::unix::fs::symlink(r.root.join("nowhere"), &wt).unwrap();
    let err = r.fails(&r.main, &["wt", "new", "s/a"]);
    assert!(!err.contains("all the same"), "{err}");
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
    let config = std::fs::read_to_string(r.main.join(".git/config")).unwrap();
    assert!(!config.contains("s/a"), "{config}");
    // What it names clears the way.
    assert!(
        err.contains(&format!(
            "`rm {0}`, then `git worktree remove {0}`",
            wt.display()
        )) && !err.contains("prune"),
        "{err}"
    );
    std::fs::remove_file(&wt).unwrap();
    r.git(&r.main, &["worktree", "remove", wt.to_str().unwrap()]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
}

/// The same symlink with no record of a worktree there: nothing to prune.
#[test]
fn wt_new_over_a_dangling_symlink_says_to_delete_it() {
    let r = Repo::new("newlink");
    let dir = r.root.join("wt/s-a");
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(r.root.join("nowhere"), &dir).unwrap();
    let err = r.fails(&r.main, &["wt", "new", "s/a"]);
    assert!(
        err.contains(&format!("`rm {}`", dir.display())) && !err.contains("record"),
        "{err}"
    );
    std::fs::remove_file(&dir).unwrap();
    r.ok(&r.main, &["wt", "new", "s/a"]);
}

/// The record is under an earlier worktree root, with a symlink to nothing at its
/// path: `git worktree remove` fails while that is there, so its `rm` comes first.
#[test]
fn wt_new_over_a_dangling_symlink_under_another_root_names_both_steps() {
    let r = Repo::new("newstalelinkroot");
    let old = deleted_by_hand(&r);
    std::os::unix::fs::symlink(r.root.join("nowhere"), &old).unwrap();
    let args = ["wt", "new", "s/a"];
    let run = || {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        c.env("FIVEW_WT_ROOT", r.root.join("wt2")).output().unwrap()
    };
    let err = refusal(&run(), &args);
    assert!(
        err.contains(&format!(
            "`rm {0}`, then `git worktree remove {0}`",
            old.display()
        )) && !err.contains("prune"),
        "{err}"
    );
    assert_eq!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
    std::fs::remove_file(&old).unwrap();
    r.git(&r.main, &["worktree", "remove", old.to_str().unwrap()]);
    assert!(run().status.success());
}

/// A symlink into a directory that cannot be searched may lead to a live worktree:
/// it is not called one to nothing. A dead record on no branch says what goes with it.
#[test]
fn wt_new_calls_no_symlink_it_cannot_follow_one_to_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("newlinkshut");
    r.ok(&r.main, &["wt", "new", "a/b-c"]);
    let at = r.wt("a/b-c");
    r.git(&at, &["checkout", "-q", "--detach"]);
    let shut = r.root.join("shut");
    std::fs::create_dir(&shut).unwrap();
    std::fs::rename(&at, shut.join("moved")).unwrap();
    std::os::unix::fs::symlink(shut.join("moved"), &at).unwrap();
    let mode = |m| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    // Root searches it all the same.
    let searched = shut.join("moved").exists();
    let o = r.cli(&r.main, &["wt", "new", "a-b/c"]);
    mode(0o755);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{err}");
    assert!(searched || !err.contains("`rm "), "{err}");

    std::fs::remove_dir_all(&shut).unwrap();
    let err = r.fails(&r.main, &["wt", "new", "a-b/c"]);
    assert!(
        err.contains("a worktree on no branch, with any commit only it holds"),
        "{err}"
    );
}

/// The record at the new path is another branch's, of the same directory name, whose
/// worktree was moved: it is named, and the repair keeps it. Locked, no command to
/// drop it is.
#[test]
fn wt_new_over_a_moved_worktrees_record_names_its_branch_and_the_repair() {
    for locked in [false, true] {
        let r = Repo::new(&format!("newmoved{locked}"));
        r.ok(&r.main, &["wt", "new", "a/b-c"]);
        let at = r.wt("a/b-c");
        if locked {
            r.git(&r.main, &["worktree", "lock", at.to_str().unwrap()]);
        }
        let to = r.root.join("elsewhere");
        std::fs::rename(&at, &to).unwrap();
        std::os::unix::fs::symlink(r.root.join("nowhere"), &at).unwrap();
        let err = r.fails(&r.main, &["wt", "new", "a-b/c"]);
        assert!(
            err.contains("a/b-c's worktree")
                && err.contains("`git worktree repair <its new path>` keeps it"),
            "{err}"
        );
        assert_eq!(err.contains("worktree remove"), !locked, "{err}");
        r.git(&r.main, &["worktree", "repair", to.to_str().unwrap()]);
        std::fs::remove_file(&at).unwrap();
        r.ok(&r.main, &["wt", "new", "a-b/c"]);
        let list = r.git(&r.main, &["worktree", "list"]);
        assert!(list.contains("/elsewhere "), "{list}");
    }
}

/// A locked worktree may be on a disk that is away: its record is not dead,
/// and the branch it names is kept, at the new path and at another.
#[test]
fn wt_new_over_a_locked_record_whose_directory_is_missing_keeps_the_branch() {
    let r = Repo::new("newlocked");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let wt = r.wt("s/a");
    r.git(&r.main, &["worktree", "lock", wt.to_str().unwrap()]);
    std::fs::remove_dir_all(&wt).unwrap();
    for root in ["wt", "wt2"] {
        r.git(&r.main, &["update-ref", "-d", "refs/heads/s/a"]);
        let args = ["wt", "new", "s/a"];
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        let o = c.env("FIVEW_WT_ROOT", r.root.join(root)).output().unwrap();
        let err = refusal(&o, &args);
        assert!(!err.contains("all the same"), "{root}: {err}");
        let kept = r.git(&r.main, &["branch", "--list", "s/a"]);
        assert!(kept.contains("s/a"), "{root}: {err}");
    }
}

/// Keys an earlier branch of the name left come back as they were.
#[test]
fn a_failed_wt_new_puts_back_the_lineage_it_found() {
    let r = Repo::new("newlineage");
    let get = || r.git(&r.main, &["config", "--get-regexp", "^git-town-branch"]);
    r.git(&r.main, &["config", "git-town-branch.s/a.parent", "other"]);
    r.git(&r.main, &["config", "git-town-branch.s/a.observed", "true"]);
    r.git(&r.main, &["config", "git-town-branch.s/a.b.parent", "main"]);
    let mut before: Vec<String> = get().lines().map(String::from).collect();
    let dir = r.root.join("wt/s-a");
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(r.root.join("nowhere"), &dir).unwrap();
    r.fails(&r.main, &["wt", "new", "s/a"]);
    let mut after: Vec<String> = get().lines().map(String::from).collect();
    before.sort();
    after.sort();
    assert_eq!(after, before);
}

/// A guard, passing without #187 too: a branch that was there before is never
/// the one deleted.
#[test]
fn a_failed_wt_add_or_wt_new_never_deletes_a_branch_that_was_already_there() {
    let r = Repo::new("addkeeps");
    r.git(&r.main, &["branch", "s/a"]);
    let tip = r.git(&r.main, &["rev-parse", "s/a"]);
    let dir = r.root.join("wt/s-a");
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(r.root.join("nowhere"), &dir).unwrap();
    r.fails(&r.main, &["wt", "add", "s/a"]);
    r.fails(&r.main, &["wt", "new", "s/a"]);
    assert_eq!(r.git(&r.main, &["rev-parse", "s/a"]), tip);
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

/// What stops one worktree's removal alone (here a directory that cannot be
/// written; a mount inside it is the other) keeps that branch, listed with why,
/// and the rest are removed.
#[test]
fn wt_prune_keeps_a_branch_whose_worktree_cannot_be_removed_and_removes_the_rest() {
    let r = Repo::new("prunekeep");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.ok(&r.main, &["wt", "new", "s/b"]);
    let (a, b) = (r.wt("s/a"), r.wt("s/b"));
    let ro = ReadOnly::new(a.clone());
    let kept = format!("kept s/a — {} cannot be written", a.display());
    let out = r.ok(&r.main, &["wt", "prune"]);
    assert!(out.contains(&kept) && out.contains("remove s/b"), "{out}");
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(out.contains(&kept) && out.contains("removed s/b"), "{out}");
    assert!(!b.exists() && a.join("README").exists());
    assert_ne!(r.git(&r.main, &["branch", "--list", "s/a"]), "");
    drop(ro);
    r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(!a.exists());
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

/// #192: a ref name git takes, a worktree's path and a recorded parent, which
/// is any text a git config value holds, in `wt ls` and doctor's note.
#[test]
fn wt_ls_and_doctor_print_names_escaped_on_one_line() {
    let r = Repo::new("escaped-refs");
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    r.commit_in(&a, "a", "a\n");
    r.commit_in(&a, "b", "b\n");
    let name = "s/c\u{9b}2K\u{202e}d";
    r.git(&r.main, &["branch", name, "s/a"]);
    r.git(&r.main, &["branch", "-f", "s/keep", "s/a~1"]);
    let key = format!("git-town-branch.{name}.parent");
    r.git(&r.main, &["config", &key, "main"]);
    r.git(
        &r.main,
        &["config", "git-town-branch.s/keep.parent", "main"],
    );
    let word = r"s-c\xc2\x9b2K\xe2\x80\xaed'";
    let out = r.harmless(&r.main, &["wt", "add", name]);
    assert!(
        out.contains("\nwt: cd $'") && out.contains(&format!("/{word}\n")),
        "{out}"
    );
    let note = concat!(
        r"s/c\x9b2K\u{202e}d holds s/keep's unshipped commits but records main as its parent — ",
        r"`git config $'git-town-branch.s/c\xc2\x9b2K\xe2\x80\xaed.parent' s/keep`"
    );
    for args in [&["doctor"][..], &["wt", "ls"]] {
        let out = r.harmless(&r.main, args);
        assert!(out.lines().any(|l| l.ends_with(note)), "{args:?}: {out}");
    }
    // A path in a directory git never named, and a parent of two lines.
    let odd = r.root.join("wt/odd\x1b[2K\x1b[1Ax");
    r.git(&r.main, &["branch", "s/odd", "main"]);
    r.git(
        &r.main,
        &["worktree", "add", "-q", odd.to_str().unwrap(), "s/odd"],
    );
    r.git(&r.main, &["config", &key, "main\n\x1b[2K\x1b[1Ax"]);
    let out = r.harmless(&r.main, &["wt", "ls"]);
    let row = |at: &str, end: &str| out.lines().any(|l| l.starts_with(at) && l.ends_with(end));
    assert!(
        row(r"s/c\x9b2K\u{202e}d ", r" parent: main\n\x1b[2K\x1b[1Ax"),
        "{out}"
    );
    assert!(
        out.lines()
            .any(|l| l.starts_with("s/odd ") && l.contains(r"/odd\x1b[2K\x1b[1Ax ")),
        "{out}"
    );
    // A script would take an escaped path for the real one.
    let o = r.cli(&r.main, &["wt", "path", "s/odd"]);
    let err = refusal(&o, &["wt", "path", "s/odd"]);
    assert!(o.stdout.is_empty(), "{o:?}");
    assert!(err.ends_with("/odd\\x1b[2K\\x1b[1Ax'\n"), "{err}");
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

/// #192: a file name with a newline and an ESC sequence, in lint's list and in
/// a refusal of one line.
#[test]
fn lint_and_submit_print_a_file_name_escaped_on_one_line() {
    let name = "odd\n\x1b[2K\x1b[1Ax";
    let shown = "local symlinks committed: odd\\n\\x1b[2K\\x1b[1Ax — ";
    let (r, wt) = branch_with_symlink("lintescaped", name, |main| {
        main.join("README").display().to_string()
    });
    let out = r.harmless(&wt, &["lint", "main..core/thing"]);
    assert_eq!(
        out.lines().filter(|l| l.contains(shown)).count(),
        1,
        "{out}"
    );
    let err = r.refuses(&wt, &["submit", "1"]);
    assert!(err.contains(shown) && !err.contains('\x1b'), "{err:?}");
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
fn a_links_file_linked_outside_or_a_fifo_is_never_read() {
    let r = Repo::new("links-linked-outside");
    r.ok(&r.main, &["add", "first"]);
    let secret = secret_file(&r);
    std::os::unix::fs::symlink(&secret, r.main.join(".worktree-links")).unwrap();
    never_shows_the_secret(&r);
    // The worktree is made, its links skipped with one line naming the fix.
    let o = r.cli_within(20, &r.main, &["wt", "new", "core/linked"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("wt: no links: ")
            && err.contains(".worktree-links is a symlink; 5w does not read through one"),
        "{err}"
    );
    assert!(!err.contains("no match for"), "{err}");
    // Not tracked on the trunk: the fix is the link's `rm` alone, never a copy
    // through it, which would bring what it points at into the checkout.
    assert!(
        err.contains("— remove it (`rm ") && !err.contains("cp "),
        "{err}"
    );
    follow_fix_in(
        &r,
        &r.main,
        err.lines().find(|l| l.contains("no links")).unwrap(),
    );
    assert!(!r.main.join(".worktree-links").exists());
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), SECRET);

    mkfifo(&r.main.join(".worktree-links"));
    let linked = r.wt("core/linked");
    for (cwd, cmd) in [
        (&r.main, &["wt", "new", "core/fifo"][..]),
        (&linked, &["wt", "link"]),
    ] {
        let o = r.cli_within(20, cwd, cmd);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            err.contains(".worktree-links is not a regular file (a FIFO or device?)"),
            "{cmd:?}: {err}"
        );
    }
}

#[test]
fn a_links_line_without_a_match_is_echoed_escaped_and_cut() {
    let r = Repo::new("links-echo");
    let long = "y".repeat(500);
    std::fs::write(
        r.main.join(".worktree-links"),
        format!("nothing\x1b[2J{long}\n"),
    )
    .unwrap();
    let o = r.cli(&r.main, &["wt", "new", "core/echo"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(err.contains("wt: no match for nothing\\x1b[2Jyyy"), "{err}");
    assert!(!err.contains('\x1b') && !err.contains(&long), "{err}");
}

#[test]
fn wt_prune_never_waits_on_a_fifo_in_the_git_dir() {
    let r = Repo::new("prune-fifo");
    std::fs::create_dir_all(r.main.join(".git/rebase-merge")).unwrap();
    mkfifo(&r.main.join(".git/rebase-merge/head-name"));
    mkfifo(&r.main.join(".git/BISECT_START"));
    let o = r.cli_within(10, &r.main, &["wt", "prune"]);
    assert!(o.status.success(), "{o:?}");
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

/// Whether `dir` holds nothing (or is not there).
fn empty_dir(dir: &std::path::Path) -> bool {
    std::fs::read_dir(dir).map_or(true, |mut d| d.next().is_none())
}

#[test]
fn wt_link_and_install_refuse_a_destination_that_is_not_a_worktree_of_this_repository() {
    let r = Repo::new("linkdest");
    commit_worktrees_settings(&r, "install = \"touch ran\"");
    // A file named for a command on PATH, listed to link.
    std::fs::write(r.main.join("git"), "#!/bin/sh\n").unwrap();
    std::fs::write(r.main.join(".worktree-links"), "git\n").unwrap();
    let bin = r.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // A worktree of another repository.
    let other = Repo::new("linkdest-other");
    other.ok(&other.main, &["wt", "new", "core/o"]);
    let theirs = other.wt("core/o");
    // A worktree of this one whose path now leads elsewhere.
    r.ok(&r.main, &["wt", "new", "core/s"]);
    let swapped = r.wt("core/s");
    let elsewhere = r.root.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    swap_for_link(&swapped, &elsewhere);
    for (dest, why) in [
        (&bin, "is not the top of a worktree of this repository"),
        (&r.main, "is the primary checkout"),
        (&theirs, "is not the top of a worktree of this repository"),
        (&swapped, "is not the top of a worktree of this repository"),
        (
            &elsewhere,
            "is not the top of a worktree of this repository",
        ),
    ] {
        for cmd in ["link", "install"] {
            let args = ["wt", cmd, dest.to_str().unwrap()];
            let err = r.refuses(&r.main, &args);
            assert!(
                err.contains(why)
                    && err.contains("`5w wt ls` lists them")
                    && err.contains(&format!("`5w wt {cmd} <branch>`")),
                "{args:?}: {err}"
            );
        }
    }
    assert!(empty_dir(&bin) && empty_dir(&elsewhere));
    assert!(!r.main.join("ran").exists());
    assert!(!theirs.join("git").exists() && !theirs.join("ran").exists());
    // Honest use links as before: `wt new`, `wt add`, and `wt link` by branch or path.
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let x = r.wt("core/x");
    assert!(x.join("git").symlink_metadata().is_ok());
    r.git(&r.main, &["branch", "core/y"]);
    r.ok(&r.main, &["wt", "add", "core/y"]);
    assert!(r.wt("core/y").join("git").symlink_metadata().is_ok());
    std::fs::remove_file(x.join("git")).unwrap();
    let out = r.ok(&r.main, &["wt", "link", "core/x"]);
    assert!(out.contains("linked 1 artifact"), "{out}");
    std::fs::remove_file(x.join("git")).unwrap();
    std::fs::create_dir_all(x.join("sub")).unwrap();
    // From a directory inside the worktree, the worktree's top.
    let out = r.ok(&x.join("sub"), &["wt", "link"]);
    assert!(out.contains("linked 1 artifact"), "{out}");
    assert_eq!(
        std::fs::read_link(x.join("git")).unwrap(),
        r.main.join("git")
    );
    r.ok(&r.main, &["wt", "link", x.to_str().unwrap()]);
}

#[test]
fn wt_link_refuses_a_pattern_that_climbs_out_of_the_checkout() {
    let r = Repo::new("linkclimb");
    std::fs::write(r.main.join(".env"), "x\n").unwrap();
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let x = r.wt("core/x");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret"), "s\n").unwrap();
    std::fs::write(r.main.join(".worktree-links"), "../outside/secret\n").unwrap();
    let err = r.refuses(&r.main, &["wt", "link", "core/x"]);
    assert!(
        err.contains("link pattern ../outside/secret has a `..` component")
            && err.contains("remove it from .worktree-links"),
        "{err}"
    );
    // Linked at the same path inside the worktree: beside it, in the worktree root.
    assert!(!x.join("../outside").exists() && !x.join("secret").exists());
    // Refused before a branch or worktree is made.
    r.refuses(&r.main, &["wt", "new", "core/y"]);
    assert!(!r.git(&r.main, &["branch", "--list"]).contains("core/y"));
    r.git(&r.main, &["branch", "core/z"]);
    r.refuses(&r.main, &["wt", "add", "core/z"]);
    assert!(
        r.fails(&r.main, &["wt", "path", "core/z"])
            .contains("no worktree")
    );
    // An absolute pattern is anchored at the checkout, as in `.gitignore`: it
    // matches the outside file by no path, and `/.env` is the checkout's `.env`.
    let abs = outside.join("secret");
    std::fs::write(
        r.main.join(".worktree-links"),
        format!("{}\n/.env\n", abs.display()),
    )
    .unwrap();
    let out = r.ok(&r.main, &["wt", "link", "core/x"]);
    assert!(
        out.contains(&format!("no match for {}", abs.display())),
        "{out}"
    );
    assert_eq!(
        std::fs::read_link(x.join(".env")).unwrap(),
        r.main.join(".env")
    );
    assert!(!x.join(abs.strip_prefix("/").unwrap()).exists());
}

#[test]
fn wt_link_never_writes_through_a_symlink_in_the_worktree() {
    let r = Repo::new("linkthrough");
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let x = r.wt("core/x");
    std::fs::create_dir_all(r.main.join("cache/deep")).unwrap();
    std::fs::write(r.main.join("cache/a"), "a\n").unwrap();
    std::fs::write(r.main.join("cache/deep/b"), "b\n").unwrap();
    std::fs::write(r.main.join("conf"), "c\n").unwrap();
    std::fs::write(
        r.main.join(".worktree-links"),
        "cache/a\ncache/deep/b\nconf\n",
    )
    .unwrap();
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    // A parent of a link, and a link's own path, each a symlink out of the worktree.
    std::os::unix::fs::symlink(&outside, x.join("cache")).unwrap();
    std::os::unix::fs::symlink(outside.join("conf"), x.join("conf")).unwrap();
    let o = r.cli(&r.main, &["wt", "link", "core/x"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("not linking cache/a: cache in the worktree is a symlink"),
        "{err}"
    );
    assert!(empty_dir(&outside), "{err}");
    assert_eq!(
        std::fs::read_link(x.join("conf")).unwrap(),
        outside.join("conf")
    );
    // A link an earlier pattern made to the directory itself is no obstacle.
    std::fs::remove_file(x.join("cache")).unwrap();
    std::fs::remove_file(x.join("conf")).unwrap();
    std::fs::write(r.main.join(".worktree-links"), "cache\ncache/a\nconf\n").unwrap();
    let o = r.cli(&r.main, &["wt", "link", "core/x"]);
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(o.status.success() && !err.contains("not linking"), "{err}");
    assert!(
        out.contains("linked 2 artifact(s), 1 already present"),
        "{out}"
    );
}

#[test]
fn hardened_wt_link_keeps_to_the_worktree_root_and_out_of_symlinked_sources() {
    let r = Repo::new("hardlinkdest");
    std::fs::write(r.main.join("tool"), "t\n").unwrap();
    // A directory in the checkout that is a symlink out of it.
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("id"), "k\n").unwrap();
    std::os::unix::fs::symlink(&outside, r.main.join("secrets")).unwrap();
    std::fs::write(
        r.main.join(".worktree-links"),
        "tool\nsecrets/*\nsecrets/id\n",
    )
    .unwrap();
    // A worktree git records, made by hand outside the worktree root.
    let by_hand = r.root.join("by-hand");
    r.git(
        &r.main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "core/h",
            by_hand.to_str().unwrap(),
        ],
    );
    // Not hardened: it may be linked into, and the symlinked directory is followed.
    let out = r.ok(&r.main, &["wt", "link", "core/h"]);
    assert!(
        out.contains("linked 2 artifact(s), 1 already present"),
        "{out}"
    );
    assert!(by_hand.join("secrets/id").symlink_metadata().is_ok());
    std::fs::remove_file(by_hand.join("tool")).unwrap();
    std::fs::remove_dir_all(by_hand.join("secrets")).unwrap();
    allowlist(&r, &[r.main.to_str().unwrap()]);
    r.git(&r.main, &["config", "--add", "5w.link", "tool"]);
    r.git(&r.main, &["config", "--add", "5w.link", "secrets/*"]);
    r.git(&r.main, &["config", "--add", "5w.link", "secrets/id"]);
    for cmd in ["link", "install"] {
        let err = r.refuses(&r.main, &["wt", cmd, "core/h"]);
        assert!(
            err.contains("is not under the worktree root") && err.contains("`git worktree move`"),
            "{err}"
        );
    }
    assert!(empty_dir(&by_hand.join("secrets")) && !by_hand.join("tool").exists());
    // Under the root it links, but nothing through the symlink out of the checkout.
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let x = r.wt("core/x");
    std::fs::remove_file(x.join("tool")).unwrap();
    let o = r.cli(&r.main, &["wt", "link", "core/x"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(
        err.contains("not looking into secrets: it leads out of the checkout"),
        "{err}"
    );
    assert!(x.join("tool").symlink_metadata().is_ok());
    assert!(!x.join("secrets").exists(), "{err}");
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
    assert!(r.root.join(".repo/core-x").is_dir(), "{err}");
    assert!(!r.root.join("moved").exists(), "{err}");
    r.git(&r.main, &["branch", "core/y"]);
    r.ok_with_relative_wt(&r.main, &["wt", "add", "core/y"]);
    assert!(r.root.join(".repo/core-y").is_dir());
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
fn a_root_through_a_symlink_that_cannot_be_followed_is_not_called_a_symlink_to_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("rootlocked");
    let locked = r.root.join("locked");
    std::fs::create_dir_all(locked.join("inside")).unwrap();
    std::os::unix::fs::symlink(locked.join("inside"), r.root.join("lnk")).unwrap();
    commit_worktrees_settings(&r, "root = \"../lnk\"");
    let mode = |m: u32| std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(m));
    mode(0o000).unwrap();
    // Root reads a directory whatever its mode: the target is there to follow.
    if std::fs::read_dir(locked.join("inside")).is_ok() {
        mode(0o755).unwrap();
        return;
    }
    let args = ["wt", "new", "core/x"];
    let o = r.cli_with_relative_wt(&r.main, &args);
    mode(0o755).unwrap();
    let err = refusal(&o, &args);
    assert!(
        err.contains("leads through a symlink that cannot be followed")
            && !err.contains("to nothing")
            && err.contains("point worktrees.root in .5w.toml"),
        "{err}"
    );
    assert!(
        !r.git(&r.main, &["branch", "--list", "core/x"])
            .contains("core/x")
    );
}

/// #274: a repository with worktrees in the default there was before goes on there,
/// hardened too, until the last is gone; nothing is moved, and a root named stands.
#[test]
fn the_old_default_root_stays_while_a_worktree_is_in_it() {
    let r = Repo::new("rootold");
    let old = r.root.join("repo-wt/w-a");
    let add = ["worktree", "add", "-q", "-b", "w/a"];
    r.git(&r.main, &[&add[..], &[old.to_str().unwrap()]].concat());
    allowlist(&r, &[r.main.to_str().unwrap()]);
    // Commands that act only under the root act there.
    std::fs::write(old.join("own"), "o\n").unwrap();
    r.ok_with_relative_wt(&r.main, &["commit", "w/a", "-m", "own", "--all"]);
    r.commit_in(&r.main, "trunk", "t\n");
    r.ok_with_relative_wt(&r.main, &["wt", "rebase", "w/a"]);
    let out = r.ok_with_relative_wt(&r.main, &["wt", "new", "w/b"]);
    assert!(r.root.join("repo-wt/w-b").is_dir(), "{out}");
    assert!(!r.root.join(".repo").exists(), "{out}");
    let out = r.ok_with_relative_wt(&r.main, &["wt", "prune"]);
    assert!(!out.contains("outside the worktree root"), "{out}");
    // A root the owner names stands over either default.
    r.git(&r.main, &["config", "5w.worktreeRoot", "../named"]);
    r.ok_with_relative_wt(&r.main, &["wt", "new", "w/c"]);
    assert!(r.root.join("named/w-c").is_dir());
    r.git(&r.main, &["config", "--unset", "5w.worktreeRoot"]);
    for b in ["w/a", "w/b"] {
        r.ok_with_relative_wt(&r.main, &["wt", "rm", b]);
    }
    // The directory left behind is no worktree.
    std::fs::create_dir_all(r.root.join("repo-wt/loose")).unwrap();
    let out = r.ok_with_relative_wt(&r.main, &["wt", "new", "w/d"]);
    assert!(r.root.join(".repo/w-d").is_dir(), "{out}");
}

/// #274: a hidden directory other programs read is never the default root, nor is one
/// that is there for something else.
#[test]
fn the_hidden_default_root_is_not_a_directory_of_something_else() {
    // `<home>/repo` would give `<home>/.repo`, as `~/config` gives `~/.config`.
    let r = Repo::new("roothome");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let mut c = Command::new(bin5w());
    c.args(["wt", "new", "w/a"]).current_dir(&r.main);
    env_with_relative_wt_root(&mut c, &r.root);
    c.env("HOME", &r.root);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(r.root.join("repo-wt/w-a").is_dir());
    assert!(!r.root.join(".repo").exists());

    let r = Repo::new("rootother");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    std::fs::create_dir_all(r.root.join(".repo/theirs")).unwrap();
    r.ok_with_relative_wt(&r.main, &["wt", "new", "w/a"]);
    assert!(r.root.join("repo-wt/w-a").is_dir());
    assert!(!r.root.join(".repo/w-a").exists());

    // `../.git` would be the git directory of what is above.
    let r = Repo::new("rootgit");
    let git = r.root.join("git");
    std::fs::rename(&r.main, &git).unwrap();
    r.ok_with_relative_wt(&git, &["wt", "new", "w/a"]);
    assert!(r.root.join("git-wt/w-a").is_dir());
    assert!(!r.root.join(".git").exists());
}

/// #274: with no root named, a worktree in either default is 5w's, whichever new ones
/// go in: one made by hand in the other does not strand it.
#[test]
fn a_worktree_in_either_default_root_goes_on_working() {
    let r = Repo::new("rootboth");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    r.ok_with_relative_wt(&r.main, &["wt", "new", "w/a"]);
    let a = r.root.join(".repo/w-a");
    let add = |b: &str, at: &str| {
        let at = r.root.join(at);
        let at = at.to_str().unwrap();
        r.git(&r.main, &["worktree", "add", "-q", "-b", b, at]);
    };
    // One that is the old default itself holds none, so new ones do not go inside it.
    add("w/hand", "repo-wt");
    r.ok_with_relative_wt(&r.main, &["wt", "new", "w/b"]);
    assert!(r.root.join(".repo/w-b").is_dir());
    let hand = r.root.join("repo-wt");
    r.git(&r.main, &["worktree", "remove", hand.to_str().unwrap()]);
    add("w/old", "repo-wt/w-old");
    std::fs::write(a.join("own"), "o\n").unwrap();
    r.ok_with_relative_wt(&r.main, &["commit", "w/a", "-m", "own", "--all"]);
    r.commit_in(&r.main, "trunk", "t\n");
    r.ok_with_relative_wt(&r.main, &["wt", "rebase", "w/a"]);
    r.ok_with_relative_wt(&r.main, &["wt", "link", a.to_str().unwrap()]);
    let out = r.ok_with_relative_wt(&r.main, &["wt", "prune"]);
    assert!(!out.contains("outside the worktree root"), "{out}");

    // An absolute link into either is local, whatever is there now.
    r.ok_with_relative_wt(&r.main, &["add", "x", "@w"]);
    let old = r.root.join("repo-wt/w-old");
    r.git(&r.main, &["worktree", "remove", old.to_str().unwrap()]);
    std::os::unix::fs::symlink(r.root.join("repo-wt/other/x"), a.join("l")).unwrap();
    r.git(&a, &["add", "l"]);
    r.git(&a, &["commit", "-qm", "link"]);
    let o = r.cli_with_relative_wt(&r.main, &["submit", "1", "w/a"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("local symlinks committed: l"), "{err}");
}

/// #282: `../.claude` and `../.github` are folders other programs read, so no root,
/// however a setting spells it, and with or without the allowlist.
#[test]
fn a_root_that_is_dot_claude_or_dot_github_beside_the_repository_is_refused() {
    let r = Repo::new("rootreserved");
    r.git(&r.main, &["branch", "core/y"]);
    let link = |to: &str, at: &str| {
        std::os::unix::fs::symlink(r.root.join(to), r.root.join(at)).unwrap();
    };
    std::fs::create_dir(r.root.join(".claude")).unwrap();
    std::fs::create_dir(r.root.join("gh-real")).unwrap();
    link(".claude", "lnk");
    link("gh-real", ".github");
    link("", "alias");
    let alias = r.root.join("alias/.CLAUDE");
    let run = |args: &[&str], var: Option<&str>| {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&r.main);
        env_with_relative_wt_root(&mut c, &r.root);
        if let Some(v) = var {
            c.env("FIVEW_WT_ROOT", v);
        }
        c.output().unwrap()
    };
    let refused = |root: &str, var: Option<&str>, fix: &str| {
        for args in [["wt", "new", "core/x"], ["wt", "add", "core/y"]] {
            let err = refusal(&run(&args, var), &args);
            assert!(
                err.contains("is a folder other programs read")
                    && err.contains(fix)
                    && err.contains("../repo-wt"),
                "{root}: {err}"
            );
        }
        let made = r.git(&r.main, &["branch", "--list", "core/x"]);
        assert!(!made.contains("core/x"), "{root}");
    };
    let roots = [
        "../.claude",
        "../.github",
        "../.claude//",
        "../.Claude",
        "../.GITHUB/.",
        "../none/../.claude",
        "../repo/../.github/",
        // Through a symlink to it, and the directory it is itself a symlink to.
        "../lnk",
        "../gh-real",
        alias.to_str().unwrap(),
    ];
    for root in roots {
        refused(root, Some(root), "FIVEW_WT_ROOT");
    }
    commit_worktrees_settings(&r, "root = \"../.claude/\"");
    refused("committed", None, "point worktrees.root in .5w.toml");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    for root in roots {
        r.git(&r.main, &["config", "5w.worktreeRoot", root]);
        refused(root, None, "`git config 5w.worktreeRoot <dir>`");
    }
    let o = run(&["doctor"], None);
    let out = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
    let why = "(5w.worktreeRoot) is a folder other programs read";
    assert!(!o.status.success() && out.contains(why), "{out}");
    let held = std::fs::read_dir(r.root.join(".claude")).unwrap().count();
    assert_eq!(held, 0);
    // A name that only starts or ends like it is another folder.
    for (root, branch) in [("../.claude-wt", "core/a"), ("../claude", "core/b")] {
        let o = run(&["wt", "new", branch], Some(root));
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
}

/// #283: so is any root below either, however deep and whether it is there or not.
#[test]
fn a_root_below_dot_claude_or_dot_github_is_refused() {
    let r = Repo::new("rootbelow");
    r.git(&r.main, &["branch", "core/y"]);
    let link = |to: &str, at: &str| {
        std::os::unix::fs::symlink(r.root.join(to), r.root.join(at)).unwrap();
    };
    std::fs::create_dir_all(r.root.join(".claude/agents")).unwrap();
    std::fs::create_dir_all(r.root.join("gh-real/workflows")).unwrap();
    std::fs::create_dir(r.root.join("away")).unwrap();
    std::fs::create_dir_all(r.root.join(".Claude/agents")).unwrap();
    link(".claude/agents", "lnk");
    link(".Claude/agents", "lnk-case");
    link("gh-real", ".github");
    link("away", ".claude/out");
    link("", "alias");
    let alias = r.root.join("alias/.claude/new/deep");
    let run = |args: &[&str], var: Option<&str>| {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&r.main);
        env_with_relative_wt_root(&mut c, &r.root);
        if let Some(v) = var {
            c.env("FIVEW_WT_ROOT", v);
        }
        c.output().unwrap()
    };
    let refused = |root: &str, var: Option<&str>, fix: &str| {
        for args in [["wt", "new", "core/x"], ["wt", "add", "core/y"]] {
            let err = refusal(&run(&args, var), &args);
            assert!(
                err.contains("is a folder other programs read, or in one")
                    && err.contains(fix)
                    && err.contains("../repo-wt"),
                "{root}: {err}"
            );
        }
        let made = r.git(&r.main, &["branch", "--list", "core/x"]);
        assert!(!made.contains("core/x"), "{root}");
    };
    let roots = [
        "../.claude/agents",
        "../.github/workflows/",
        "../.Claude/new/deep",
        "../none/../.GITHUB/./new",
        // Through a symlink into it, out of it, and by what it is a symlink to.
        "../lnk",
        "../lnk/new",
        "../lnk-case",
        "../.claude/out",
        "../gh-real/workflows",
        alias.to_str().unwrap(),
    ];
    for root in roots {
        refused(root, Some(root), "FIVEW_WT_ROOT");
    }
    commit_worktrees_settings(&r, "root = \"../.claude/agents\"");
    refused("committed", None, "point worktrees.root in .5w.toml");
    let o = run(&["doctor"], None);
    let out = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
    let why = "(worktrees.root) is a folder other programs read, or in one";
    assert!(!o.status.success() && out.contains(why), "{out}");
    // A worktree already there is still found and removed.
    let old = r.root.join(".claude/agents/w-a");
    let add = ["worktree", "add", "-q", "-b", "w/a", old.to_str().unwrap()];
    r.git(&r.main, &add);
    let found = String::from_utf8(run(&["wt", "path", "w/a"], None).stdout).unwrap();
    assert!(found.contains(".claude/agents/w-a"), "{found}");
    let o = run(&["wt", "rm", "w/a"], None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!old.exists());
    // Below another folder, and in the repository's own `.claude`, is fine.
    for (root, branch) in [("../away/.claude/wt", "core/a"), (".claude/wt", "core/b")] {
        let o = run(&["wt", "new", branch], Some(root));
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    allowlist(&r, &[r.main.to_str().unwrap()]);
    for root in roots {
        r.git(&r.main, &["config", "5w.worktreeRoot", root]);
        refused(root, None, "`git config 5w.worktreeRoot <dir>`");
    }
}

/// #282: so is the default, `../.<repo>`, of a repository called `claude` or `github`.
#[test]
fn the_default_root_of_a_repository_called_claude_or_github_is_refused() {
    for name in ["claude", "GitHub"] {
        let r = Repo::new("rootnamed");
        let main = r.root.join(name);
        std::fs::rename(&r.main, &main).unwrap();
        r.git(&main, &["branch", "core/y"]);
        let other = format!("../{name}-wt");
        let refused = |fix: &str| {
            let said = |err: &str| {
                err.contains("(the default) is a folder other programs read")
                    && err.contains(fix)
                    && err.contains(&other)
            };
            for args in [["wt", "new", "core/x"], ["wt", "add", "core/y"]] {
                let err = refusal(&r.cli_with_relative_wt(&main, &args), &args);
                assert!(said(&err), "{err}");
            }
            let o = r.cli_with_relative_wt(&main, &["doctor"]);
            let out = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
            assert!(!o.status.success() && said(&out), "{out}");
        };
        refused("set worktrees.root in .5w.toml");
        allowlist(&r, &[main.to_str().unwrap()]);
        refused("`git config 5w.worktreeRoot <dir>`");
        assert!(!r.root.join(format!(".{name}")).exists());
        // What the refusal says to set.
        r.git(&main, &["config", "5w.worktreeRoot", &other]);
        r.ok_with_relative_wt(&main, &["wt", "new", "core/x"]);
        assert!(r.root.join(format!("{name}-wt/core-x")).is_dir());
    }
}

/// #282: worktrees already in such a folder are worked in, landed and removed as before.
#[test]
fn worktrees_already_in_a_refused_dot_claude_go_on_working() {
    for hardened in [false, true] {
        let mut r = Repo::new("rootstays");
        let main = r.root.join("claude");
        std::fs::rename(&r.main, &main).unwrap();
        r.main.clone_from(&main);
        if hardened {
            allowlist(&r, &[main.to_str().unwrap()]);
        }
        let trees = r.root.join(".claude");
        for b in ["a", "b", "c"] {
            let (at, branch) = (trees.join(b), format!("w/{b}"));
            let at = at.to_str().unwrap();
            r.git(&main, &["worktree", "add", "-q", "-b", &branch, at]);
        }
        let a = trees.join("a");
        let ok = |args: &[&str]| r.ok_with_relative_wt(&main, args);
        assert!(ok(&["wt", "ls"]).contains("w/a"));
        assert!(ok(&["wt", "path", "w/a"]).contains(".claude/a"));
        ok(&["add", "x", "@w"]);
        std::fs::write(a.join("own"), "o\n").unwrap();
        // `commit` and `wt rebase` run only hardened.
        if hardened {
            ok(&["commit", "w/a", "-m", "own", "--all"]);
            r.commit_in(&main, "trunk", "t\n");
            ok(&["wt", "rebase", "w/a"]);
        } else {
            r.git(&a, &["add", "own"]);
            r.git(&a, &["commit", "-qm", "own"]);
        }
        ok(&["wt", "link", a.to_str().unwrap()]);
        ok(&["submit", "1", "w/a"]);
        ok(&["accept", "1"]);
        ok(&["ship", "w/a"]);
        assert!(!a.exists());
        let out = ok(&["wt", "prune", "--yes"]);
        assert!(!trees.join("b").exists(), "{out}");
        assert!(!trees.join("c").exists(), "{out}");

        // Nor does naming the root the refusal asks for strand one.
        let d = trees.join("d");
        let add = ["worktree", "add", "-q", "-b", "w/d", d.to_str().unwrap()];
        r.git(&main, &add);
        if hardened {
            r.git(&main, &["config", "5w.worktreeRoot", "../claude-wt"]);
        } else {
            commit_worktrees_settings(&r, "root = \"../claude-wt\"");
        }
        ok(&["wt", "new", "w/e"]);
        assert!(r.root.join("claude-wt/w-e").is_dir());
        assert!(ok(&["wt", "ls"]).contains("w/d"));
        assert!(ok(&["wt", "path", "w/d"]).contains(".claude/d"));
        // It is under another root now, which these two go by.
        let out = ok(&["wt", "prune", "--yes"]);
        assert!(out.contains("kept w/d — worktree outside"), "{out}");
        if hardened {
            std::fs::write(d.join("more"), "o\n").unwrap();
            let args = ["commit", "w/d", "-m", "more", "--all"];
            let err = refusal(&r.cli_with_relative_wt(&main, &args), &args);
            assert!(err.contains("is not under the worktree root"), "{err}");
            std::fs::remove_file(d.join("more")).unwrap();
        }
        ok(&["wt", "rm", "w/d"]);
        assert!(!d.exists());
    }
}

#[test]
fn an_empty_committed_root_counts_as_unset() {
    let r = Repo::new("rootempty");
    commit_worktrees_settings(&r, "root = \"\"");
    let out = r.ok_with_relative_wt(&r.main, &["wt", "new", "core/x"]);
    // The default beside the repository, not the primary checkout itself.
    assert!(r.root.join(".repo/core-x").is_dir(), "{out}");
    assert!(!r.main.join("core-x").exists(), "{out}");
    // Hardened, an empty value is nothing to move into git config.
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let out = r.ok_with_relative_wt(&r.main, &["doctor"]);
    assert!(!out.contains("worktrees.root is not read while"), "{out}");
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
    let a = r.root.join(".repo/core-a");
    r.git(&r.main, &["branch", "core/b"]);
    r.git(&r.main, &["config", "5w.worktreeRoot", "../far/away"]);
    let args = ["wt", "prune", "--yes"];
    let o = r.cli_with_relative_wt(&r.main, &args);
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    // A worktree kept for the root fails the run, on stderr, naming the fix.
    let err = refusal(&o, &args);
    assert!(
        err.contains("wt prune kept 1 worktree: worktree root")
            && err.contains("(5w.worktreeRoot)")
            && err.contains("`git config 5w.worktreeRoot <dir>`"),
        "{err}"
    );
    assert!(
        out.contains("kept core/a — the worktree root is refused")
            && !out.contains("worktree root /"),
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
    // With no worktree kept for it, the run succeeds and still says so on stderr.
    r.git(&r.main, &["worktree", "remove", a.to_str().unwrap()]);
    let o = r.cli_with_relative_wt(&r.main, &args);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert!(
        err.starts_with("wt prune: worktree root") && err.contains("5w.worktreeRoot <dir>"),
        "{err}"
    );
    assert!(
        !r.git(&r.main, &["branch", "--list", "core/a"])
            .contains("core/a")
    );
}

#[test]
fn wt_prune_names_the_key_that_set_the_root_a_worktree_is_outside() {
    let r = Repo::new("prunekey");
    r.ok_with_relative_wt(&r.main, &["wt", "new", "core/a"]);
    // The environment's root, not the default the worktree was made under.
    let out = r.ok(&r.main, &["wt", "prune"]);
    assert!(
        out.contains("kept core/a — worktree outside the worktree root (FIVEW_WT_ROOT)"),
        "{out}"
    );
    // Hardened, the owner's git config.
    allowlist(&r, &[r.main.to_str().unwrap()]);
    r.git(&r.main, &["config", "5w.worktreeRoot", "../owner-wt"]);
    let out = r.ok_with_relative_wt(&r.main, &["wt", "prune"]);
    assert!(
        out.contains("kept core/a — worktree outside the worktree root (5w.worktreeRoot)"),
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
    submodule_checked_out(name, "core/thing")
}

pub fn submodule_checked_out(
    name: &str,
    branch: &str,
) -> (Repo, std::path::PathBuf, std::path::PathBuf) {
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
    r.ok(&r.main, &["wt", "new", branch]);
    let wt = r.wt(branch);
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

/// `worktree_with_submodule`, its submodule holding a submodule `inner` of its
/// own, checked out, with a commit in `inner` that no remote has.
fn worktree_with_nested(name: &str) -> (Repo, std::path::PathBuf) {
    let (r, wt, up) = worktree_with_submodule(name);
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
    (r, wt)
}

#[test]
fn wt_rm_refuses_a_nested_submodule_commit_no_remote_has() {
    let (r, wt) = worktree_with_nested("subnested");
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
                err.contains("has uncommitted files in its submodule sub (in ")
                    && err.contains("clean them there, then "),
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

/// `5w submit` of a worktree with a change of its own, a submodule being
/// whatever the caller made of it first.
fn submit_with(name: &str, setup: &dyn Fn(&Repo, &std::path::Path)) -> Result<String, String> {
    let (r, wt, _) = worktree_with_submodule(name);
    r.ok(&r.main, &["add", "thing"]);
    r.commit_in(&wt, "thing.txt", "done\n");
    setup(&r, &wt);
    let o = r.cli(&r.main, &["submit", "1", "core/thing"]);
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    if o.status.success() {
        Ok(out)
    } else {
        Err(out)
    }
}

#[test]
fn submit_honours_a_submodules_ignore_setting() {
    // (where it is set, key, value, what is done in the submodule, submits)
    let cases: [(&str, &str, &str, &str, bool); 8] = [
        (
            "config",
            "submodule.sub.ignore",
            "untracked",
            "untracked",
            true,
        ),
        (
            "config",
            "submodule.sub.ignore",
            "untracked",
            "edited",
            false,
        ),
        ("config", "submodule.sub.ignore", "dirty", "edited", true),
        ("config", "submodule.sub.ignore", "dirty", "untracked", true),
        ("config", "submodule.sub.ignore", "all", "edited", true),
        (
            "gitmodules",
            "submodule.sub.ignore",
            "untracked",
            "untracked",
            true,
        ),
        ("config", "diff.ignoreSubmodules", "all", "edited", true),
        ("config", "submodule.sub.ignore", "none", "untracked", false),
    ];
    for (i, (place, key, value, what, submits)) in cases.into_iter().enumerate() {
        let got = submit_with(&format!("subignore{i}"), &|r, wt| {
            if place == "gitmodules" {
                r.git(wt, &["config", "-f", ".gitmodules", key, value]);
                r.git(wt, &["commit", "-qam", "ignore"]);
            } else {
                r.git(wt, &["config", key, value]);
            }
            let sub = wt.join("sub");
            if what == "edited" {
                std::fs::write(sub.join("f"), "2\n").unwrap();
            } else {
                std::fs::write(sub.join("build.o"), "x\n").unwrap();
            }
        });
        match (got, submits) {
            (Ok(_), true) => {}
            (Err(e), false) => assert!(e.contains("has uncommitted files in"), "{i}: {e}"),
            (Ok(o), false) => panic!("case {i} ({place} {key}={value}, {what}) submitted: {o}"),
            (Err(e), true) => panic!("case {i} ({place} {key}={value}, {what}) refused: {e}"),
        }
    }
}

/// A submodule's name is bytes: one that is not UTF-8 has its setting read too.
#[cfg(target_os = "linux")]
#[test]
fn submit_honours_the_ignore_setting_of_a_submodule_whose_name_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    for (value, submits) in [("untracked", true), ("none", false)] {
        let got = submit_with(&format!("subignorebytes{submits}"), &|r, wt| {
            let gd = r.git(wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
            let kept = Path::new(&gd).join("modules");
            let named = kept.join(std::ffi::OsStr::from_bytes(b"s\xff"));
            std::fs::rename(kept.join("sub"), &named).unwrap();
            let gitfile = [b"gitdir: ", named.as_os_str().as_bytes(), b"\n"].concat();
            std::fs::write(wt.join("sub/.git"), gitfile).unwrap();
            let text = std::fs::read_to_string(wt.join(".gitmodules")).unwrap();
            let (head, rest) = text.split_once("\"sub\"").unwrap();
            let ignore = format!("{}\n\tignore = {value}\n", rest.trim_end());
            let text = [head.as_bytes(), b"\"s\xff\"", ignore.as_bytes()].concat();
            std::fs::write(wt.join(".gitmodules"), text).unwrap();
            r.git(wt, &["commit", "-qam", "rename"]);
            std::fs::write(wt.join("sub/build.o"), "x\n").unwrap();
        });
        match submits {
            true => assert!(got.is_ok(), "{got:?}"),
            false => assert!(
                got.as_ref()
                    .is_err_and(|e| e.contains("has uncommitted files in")),
                "{got:?}"
            ),
        }
    }
}

#[test]
fn an_untracked_fifo_in_a_submodule_blocks_nothing() {
    let (r, wt, _) = worktree_with_submodule("subfifo");
    // git can never record one, and does not list it as untracked.
    mkfifo(&wt.join("sub/p.fifo"));
    r.ok(&r.main, &["add", "thing"]);
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&r.main, &["submit", "1", "core/thing"]);
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(!wt.exists());
}

/// What a refusal describes, done by hand as its owner would: the submodule's
/// directory `rel` moved out of the worktree whole (or removed, for `discard`),
/// an empty directory left in its place.
fn act(r: &Repo, wt: &std::path::Path, rel: &str, discard: bool) {
    let d = wt.join(rel);
    if discard {
        std::fs::remove_dir_all(&d).unwrap();
    } else {
        let aside = r.root.join("aside");
        std::fs::create_dir_all(&aside).unwrap();
        std::fs::rename(&d, aside.join(d.file_name().unwrap())).unwrap();
    }
    std::fs::create_dir(&d).unwrap();
}

/// A submodule message prints no command: no backtick span, nothing to paste.
fn no_command(err: &str) {
    assert!(
        !err.contains('`') && !err.contains("rm -rf") && !err.contains("mv "),
        "a command was printed: {err}"
    );
}

/// The submodule `sub` of `wt` with its history in a `.git` directory of its
/// own; the git directory git kept for it is left or taken away.
fn in_tree_history(
    name: &str,
    keep_modules: bool,
) -> (Repo, std::path::PathBuf, std::path::PathBuf) {
    let (r, wt, up) = worktree_with_submodule(name);
    let sub = wt.join("sub");
    std::fs::remove_dir_all(&sub).unwrap();
    r.git(&wt, &["clone", "-q", up.to_str().unwrap(), "sub"]);
    assert!(sub.join(".git").is_dir());
    let gd = r.git(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    let modules = std::path::PathBuf::from(gd).join("modules/sub");
    assert!(modules.is_dir());
    if !keep_modules {
        std::fs::remove_dir_all(&modules).unwrap();
    }
    (r, wt, modules)
}

#[test]
fn a_history_kept_inside_the_worktree_is_never_deleted_and_the_advice_saves_it() {
    for keep_modules in [true, false] {
        let (r, wt, _) = in_tree_history(&format!("subforce{keep_modules}"), keep_modules);
        let sub = wt.join("sub");
        std::fs::write(sub.join("unpushed"), "x\n").unwrap();
        let mut err = String::new();
        for args in [
            &["wt", "rm", "core/thing", "--force"][..],
            &["wt", "rm", "core/thing"],
        ] {
            err = r.refuses(&r.main, args);
            assert!(
                err.contains("submodule sub") && err.contains("a .git directory inside"),
                "{keep_modules}: {err}"
            );
            assert!(
                sub.join(".git/HEAD").exists() && wt.join("cache/a").exists(),
                "{keep_modules}: {args:?} deleted the history or stripped links"
            );
        }
        // Submit and ship refuse the same way, before anything lands.
        r.ok(&r.main, &["add", "thing"]);
        r.commit_in(&wt, "thing.txt", "done\n");
        let trunk = r.git(&r.main, &["rev-parse", "main"]);
        let ship = r.refuses(&r.main, &["ship", "--force", "core/thing"]);
        assert!(ship.contains("a .git directory inside"), "{ship}");
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
        no_command(&err);
        // What it describes, done by hand: the whole directory goes, files and all.
        act(&r, &wt, "sub", false);
        let moved = r.root.join("aside/sub");
        assert!(moved.join(".git/HEAD").exists() && moved.join("unpushed").exists());
        r.ok(&r.main, &["submit", "1", "core/thing"]);
        r.ok(&r.main, &["wt", "rm", "core/thing"]);
        assert!(!wt.exists());
    }
}

#[test]
fn following_the_advice_never_runs_a_command_the_in_tree_repository_names() {
    let (r, wt, _) = in_tree_history("subplanted", true);
    let sub = wt.join("sub");
    let marker = r.root.join("planted-ran");
    let hook = r.root.join("planted.sh");
    std::fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    r.git(&sub, &["config", "core.fsmonitor", hook.to_str().unwrap()]);
    // Git run inside it would obey that.
    r.git(&sub, &["status", "--porcelain"]);
    assert!(marker.exists(), "the planted hook did not run");
    std::fs::remove_file(&marker).unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(!marker.exists(), "5w ran it: {err}");
    no_command(&err);
    act(&r, &wt, "sub", false);
    assert!(!marker.exists(), "the advice ran it: {err}");
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(!marker.exists());
}

#[test]
fn an_embedded_repository_with_no_gitmodules_entry_is_refused_and_clearing_it_by_hand_unblocks_wt_rm()
 {
    let (r, wt, _) = worktree_with_submodule("subembedded");
    let emb = wt.join("emb");
    std::fs::create_dir_all(&emb).unwrap();
    r.git(&emb, &["init", "-q", "-b", "main"]);
    r.commit_in(&emb, "e", "1\n");
    r.git(&wt, &["add", "emb"]);
    r.git(&wt, &["commit", "-qm", "embed"]);
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(
        err.contains("submodule emb") && err.contains("a .git directory inside"),
        "{err}"
    );
    assert!(emb.join(".git/HEAD").exists());
    no_command(&err);
    act(&r, &wt, "emb", false);
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(!wt.exists());
}

#[test]
fn a_gitfile_with_no_kept_directory_is_named_and_clearing_it_by_hand_unblocks_wt_rm() {
    let (r, wt, _) = worktree_with_submodule("gitfilebare");
    let gd = r.git(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    std::fs::remove_dir_all(std::path::Path::new(&gd).join("modules")).unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(
        err.contains("submodule sub")
            && err.contains("its .git is a gitfile")
            && err.contains("discards its working files")
            && !err.contains("absorbgitdirs"),
        "{err}"
    );
    no_command(&err);
    act(&r, &wt, "sub", true);
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(!wt.exists());
}

#[test]
fn a_nested_gitfile_with_no_kept_directory_is_named_and_clearing_it_by_hand_unblocks_wt_rm() {
    let (r, wt) = worktree_with_nested("gitfilenested");
    // The commit nobody has goes with the directory the advice empties; the
    // refusal under test is about the unreadable inner submodule.
    let gd = r.git(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    std::fs::remove_dir_all(std::path::Path::new(&gd).join("modules/sub/modules")).unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(
        err.contains("submodule sub/inner") && err.contains("its .git is a gitfile"),
        "{err}"
    );
    no_command(&err);
    act(&r, &wt, "sub/inner", true);
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(!wt.exists());
}

#[test]
fn a_non_empty_directory_where_a_submodule_is_not_checked_out_is_not_deleted_by_wt_rm() {
    // (what sits at sub/) a bare repository; a clone whose `.git` was moved away.
    for how in ["bare", "moved"] {
        let (r, wt, up) = worktree_with_submodule(&format!("substray{how}"));
        let sub = wt.join("sub");
        std::fs::remove_dir_all(&sub).unwrap();
        if how == "bare" {
            r.git(&wt, &["clone", "-q", "--bare", up.to_str().unwrap(), "sub"]);
        } else {
            r.git(&wt, &["clone", "-q", up.to_str().unwrap(), "sub"]);
            std::fs::write(sub.join("mine"), "x\n").unwrap();
            std::fs::rename(sub.join(".git"), r.root.join("aside-git")).unwrap();
        }
        r.ok(&r.main, &["add", "thing"]);
        r.commit_in(&wt, "thing.txt", "done\n");
        let trunk = r.git(&r.main, &["rev-parse", "main"]);
        let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
        assert!(
            err.contains("submodule sub") && err.contains("--force"),
            "{how}: {err}"
        );
        assert!(sub.read_dir().unwrap().next().is_some(), "{how}: deleted");
        let ship = r.refuses(&r.main, &["ship", "--force", "core/thing"]);
        assert!(
            ship.contains("submodule sub") && ship.contains("move or delete them"),
            "{how}: {ship}"
        );
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk, "{how}");
        // The user's explicit discard.
        r.ok(&r.main, &["wt", "rm", "core/thing", "--force"]);
        assert!(!wt.exists());
    }
}

/// A worktree `core/thing` of a fresh repository, a gitlink recorded at `path`
/// (a commit that never needs its object), the directory for it made by `make`.
fn planted(name: &str, path: &str) -> (Repo, std::path::PathBuf) {
    let r = Repo::new(name);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    let sha = "1".repeat(40);
    r.git(
        &wt,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{sha},{path}"),
        ],
    );
    r.git(&wt, &["commit", "-qm", "plant"]);
    (r, wt)
}

#[test]
fn a_submodule_path_someone_chose_never_makes_the_advice_a_command_of_theirs() {
    for (i, state) in ["dir", "gitfile"].into_iter().enumerate() {
        // Each path, and what it would do if pasted into a shell.
        let victim_name = |r: &Repo| r.root.join("victim");
        let path_of = |j: usize, r: &Repo| match j {
            0 => "x';touch PWNED;'".to_string(),
            1 => format!("y' '{}", victim_name(r).display()),
            2 => "z`touch PWNED`z".into(),
            3 => "n\ntouch PWNED\nn".into(),
            4 => "r\u{202e}txt".into(),
            _ => "e\x1b[2K\x1b[1Ae".into(),
        };
        for j in 0..6 {
            let r0 = Repo::new(&format!("hostile{i}{j}"));
            let path = path_of(j, &r0);
            drop(r0);
            let (r, wt) = planted(&format!("hostile{i}{j}"), &path);
            let victim = victim_name(&r);
            std::fs::create_dir_all(&victim).unwrap();
            std::fs::write(victim.join("precious"), "x\n").unwrap();
            let dir = wt.join(&path);
            std::fs::create_dir_all(&dir).unwrap();
            if state == "dir" {
                r.git(&dir, &["init", "-q", "-b", "main"]);
            } else {
                std::fs::write(dir.join(".git"), "gitdir: /nonexistent\n").unwrap();
            }
            let err = r.refuses(&r.main, &["wt", "rm", "core/thing", "--force"]);
            let what = format!("{state} {path:?}: {err}");
            assert!(
                err.chars().all(|c| !c.is_control() || c == '\n'),
                "raw control character: {what}"
            );
            no_command(&err);
            assert!(err.contains("by hand"), "{what}");
            // Inert if pasted: nothing a shell reads as a word break or a
            // command, no bidirectional control.
            assert!(
                !err.contains("touch PWNED") && !err.contains('\u{202e}') && !err.contains("';"),
                "{what}"
            );
            assert!(victim.join("precious").exists(), "{what}");
            for stray in [
                wt.join("PWNED"),
                r.root.join("scratch/PWNED"),
                r.root.join("PWNED"),
            ] {
                assert!(!stray.exists(), "{what}");
            }
            assert!(dir.exists(), "{what}");
        }
    }
}

#[test]
fn a_submodule_path_through_a_symlink_gets_no_command_and_nothing_is_touched() {
    // `rm`: the gitlink a/x, a a link to a directory of the owner's, x there
    // another repository's checkout with a gitfile naming nothing kept.
    let (r, wt) = planted("linkrm", "a/x");
    let other = r.root.join("other");
    std::fs::create_dir_all(other.join("x")).unwrap();
    std::fs::write(other.join("x/.git"), "gitdir: /nonexistent\n").unwrap();
    std::fs::write(other.join("x/precious"), "x\n").unwrap();
    std::os::unix::fs::symlink(&other, wt.join("a")).unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(
        !err.contains('`') && !err.contains("rm -rf") && err.contains("is a symlink"),
        "{err}"
    );
    assert!(other.join("x/precious").exists() && other.join("x/.git").exists());
    // `mv`: the gitlink a/proj, a a link to the directory holding a real clone.
    let (r, wt) = planted("linkmv", "a/proj");
    let parent = r.root.join("parent");
    std::fs::create_dir_all(parent.join("proj")).unwrap();
    r.git(&parent.join("proj"), &["init", "-q", "-b", "main"]);
    std::os::unix::fs::symlink(&parent, wt.join("a")).unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(
        !err.contains('`')
            && !err.contains("a .git directory inside")
            && err.contains("is a symlink"),
        "{err}"
    );
    assert!(parent.join("proj/.git/HEAD").exists());
}

/// A path of bytes that are not UTF-8.
fn raw_path(b: &[u8]) -> std::path::PathBuf {
    use std::os::unix::ffi::OsStrExt;
    std::path::PathBuf::from(std::ffi::OsStr::from_bytes(b))
}

/// #250: a worktree's path is read whole, as bytes: a newline in it starts no field and
/// no record, and one that is not UTF-8 is not printed as another path.
#[test]
fn a_worktree_path_with_a_newline_plants_no_record() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("wtnewline");
    let add = |branch: &str, at: &Path| {
        let mut c = Command::new("git");
        c.args(["worktree", "add", "-q", "-b", branch])
            .arg(at)
            .current_dir(&r.main);
        env(&mut c, &r.root);
        assert!(c.output().unwrap().status.success());
    };
    r.git(&r.main, &["branch", "s/b"]);
    add("raw", &r.root.join(raw_path(b"raw\xff")));
    // Names a worktree for s/b, which has none, at a path of the namer's choosing.
    let planted = r
        .root
        .join("w\n\nworktree /planted\nbranch refs/heads/s/b\n\nworktree /x");
    std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
    add("nl", &planted);
    let none = |out: &str| assert!(out.contains("no worktree for s/b"), "{out}");
    none(&r.refuses(&r.main, &["wt", "path", "s/b"]));
    for b in ["nl", "raw"] {
        let err = r.refuses(&r.main, &["wt", "path", b]);
        assert!(err.contains("cannot be printed as it is"), "{b}: {err}");
    }

    // A git with no `-z` there: refused while such a path is about, then as ever.
    let path = std::env::var("PATH").unwrap();
    let git = std::env::split_paths(&path)
        .map(|d| d.join("git"))
        .find(|g| g.is_file())
        .unwrap();
    let bin = r.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("git"),
        format!(
            "#!/bin/sh\ncase \"$*\" in *'worktree list --porcelain -z') echo 'error: unknown switch `z' >&2; exit 129;; esac\nexec '{}' \"$@\"\n",
            git.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(bin.join("git"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let old = || {
        let args = ["wt", "path", "s/b"];
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        c.env("PATH", format!("{}:{path}", bin.display()));
        refusal(&c.output().unwrap(), &args)
    };
    let err = old();
    assert!(err.contains("has a newline in its path"), "{err}");
    std::fs::remove_dir_all(r.root.join("w\n\nworktree ")).unwrap();
    r.git(&r.main, &["worktree", "prune"]);
    std::fs::write(r.main.join(".git/worktrees/stray"), "").unwrap();
    none(&old());
}

/// #250: what `wt rm` checks and what it has git remove are one directory, though another
/// worktree's path looks the same once its bytes are read as text.
#[test]
fn wt_rm_removes_the_worktree_it_checked_whatever_its_bytes() {
    let r = Repo::new("wtbytes");
    let add = |branch: &str, at: &Path| {
        let mut c = Command::new("git");
        c.args(["worktree", "add", "-q", "-b", branch])
            .arg(at)
            .current_dir(&r.main);
        env(&mut c, &r.root);
        assert!(c.output().unwrap().status.success());
    };
    let (raw, twin) = (
        r.root.join(raw_path(b"raw\xff")),
        r.root.join("raw\u{fffd}"),
    );
    add("raw", &raw);
    add("twin", &twin);
    std::fs::write(twin.join("unsaved"), "1\n").unwrap();

    // Read and checked as its own worktree while it is there.
    std::fs::write(raw.join("mine"), "1\n").unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", "raw"]);
    assert!(err.contains("has uncommitted or untracked files"), "{err}");

    // Its directory gone, only its own record goes.
    std::fs::remove_dir_all(&raw).unwrap();
    r.ok(&r.main, &["wt", "rm", "raw"]);
    assert!(twin.join("unsaved").exists());
    let err = r.refuses(&r.main, &["wt", "path", "raw"]);
    assert!(err.contains("no worktree for raw"), "{err}");
}

#[test]
fn a_submodule_whose_path_is_not_utf8_is_still_found_and_its_history_kept() {
    let r = Repo::new("rawpath");
    r.ok(&r.main, &["add", "thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    let name = raw_path(b"bad\xff");
    let dir = wt.join(&name);
    std::fs::create_dir_all(&dir).unwrap();
    r.git(&dir, &["init", "-q", "-b", "main"]);
    // A commit no remote has, in a history that sits in the directory.
    r.commit_in(&dir, "f", "1\n");
    let sha = r.git(&dir, &["rev-parse", "HEAD"]);
    let mut spec = std::ffi::OsString::from(format!("160000,{sha},"));
    spec.push(name.as_os_str());
    let mut c = Command::new("git");
    c.arg("update-index")
        .arg("--add")
        .arg("--cacheinfo")
        .arg(&spec)
        .current_dir(&wt);
    env(&mut c, &r.root);
    assert!(c.output().unwrap().status.success());
    r.git(&wt, &["commit", "-qm", "plant"]);
    let kept = |why: &str| {
        assert!(dir.join(".git/HEAD").exists(), "{why}: history deleted");
        assert!(wt.exists(), "{why}: worktree removed");
    };
    for args in [
        &["wt", "rm", "core/thing"][..],
        &["wt", "rm", "core/thing", "--force"],
        &["ship", "--force", "core/thing"],
    ] {
        let err = r.refuses(&r.main, args);
        assert!(err.contains("a .git directory inside"), "{args:?}: {err}");
        assert!(err.chars().all(|c| !c.is_control() || c == '\n'), "{err}");
        kept(&format!("{args:?}"));
    }
    r.git(&r.main, &["merge", "-q", "--ff-only", "core/thing"]);
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(out.contains("kept"), "{out}");
    kept("prune");
}

/// Rewrite the worktree's index so its entry `from` reads `to`, the same length,
/// and fix the checksum git ends it with: an index git reads without complaint.
fn forge_index(r: &Repo, wt: &std::path::Path, from: &[u8], to: &[u8]) {
    assert_eq!(from.len(), to.len());
    let gd = r.git(wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    let file = std::path::Path::new(&gd).join("index");
    let mut b = std::fs::read(&file).unwrap();
    let at = b
        .windows(from.len())
        .position(|w| w == from)
        .expect("entry");
    b[at..at + from.len()].copy_from_slice(to);
    let n = b.len() - 20;
    let sum = sha1(&b[..n]);
    b[n..].copy_from_slice(&sum);
    std::fs::write(&file, b).unwrap();
}

#[test]
fn an_index_entry_leading_out_of_the_worktree_stops_every_command_and_touches_nothing() {
    // (entry as written, as forged, the neighbour it would reach)
    for (i, (from, to, victim)) in [
        ("--/core-other", "../core-other", "wt/core-other"),
        ("--/--/r", "../../r", "r"),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Repo::new(&format!("forged{i}"));
        r.ok(&r.main, &["add", "thing"]);
        r.ok(&r.main, &["wt", "new", "core/thing"]);
        let wt = r.wt("core/thing");
        let sha = "1".repeat(40);
        r.git(
            &wt,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{sha},{from}"),
            ],
        );
        forge_index(&r, &wt, from.as_bytes(), to.as_bytes());
        r.git(&wt, &["commit", "-qm", "forged"]);
        let victim = r.root.join(victim);
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join(".git"), "gitdir: /nonexistent\n").unwrap();
        std::fs::write(victim.join("precious"), "x\n").unwrap();
        for args in [
            &["wt", "rm", "core/thing", "--force"][..],
            &["submit", "1", "core/thing"],
            &["ship", "--force", "core/thing"],
        ] {
            let err = r.refuses(&r.main, args);
            assert!(
                err.contains("is not a plain relative path"),
                "{args:?}: {err}"
            );
            no_command(&err);
        }
        // Landed on the trunk by plumbing, as git takes the entry, so that the
        // branch is prunable and prune reaches the submodule check.
        let tip = r.git(&wt, &["rev-parse", "HEAD"]);
        r.git(&r.main, &["update-ref", "refs/heads/main", &tip]);
        let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
        assert!(out.contains("not a plain relative path"), "{out}");
        assert!(victim.join("precious").exists() && victim.join(".git").exists());
        assert!(wt.exists());
    }
}

#[test]
fn a_gitmodules_entry_git_would_ignore_is_skipped_and_harmless() {
    // `../../../x` from `<gitdir>/modules` is `<common>/x`: a name used as a
    // directory would reach there.
    for (i, (name, path)) in [("../../../x", "sub"), ("sub", "./sub")]
        .into_iter()
        .enumerate()
    {
        let (r, wt, _) = worktree_with_submodule(&format!("badmodules{i}"));
        let common = r.git(
            &wt,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        );
        let victim = std::path::Path::new(&common).join("x");
        std::fs::create_dir_all(&victim).unwrap();
        std::fs::write(victim.join("precious"), "x\n").unwrap();
        std::fs::write(
            wt.join(".gitmodules"),
            format!("[submodule \"{name}\"]\n\tpath = {path}\n\turl = ./nowhere\n"),
        )
        .unwrap();
        r.git(&wt, &["commit", "-qam", "modules"]);
        r.ok(&r.main, &["add", "thing"]);
        r.commit_in(&wt, "thing.txt", "done\n");
        r.ok(&r.main, &["submit", "1", "core/thing"]);
        r.ok(&r.main, &["ship", "--ff", "core/thing"]);
        assert!(!wt.exists(), "{name} {path}: the worktree stayed");
        assert!(victim.join("precious").exists(), "{name} {path}");
    }
}

#[test]
fn a_gitmodules_that_is_not_a_regular_file_is_read_as_absent_and_hangs_nothing() {
    let (r, wt, _) = worktree_with_submodule("fifomodules");
    std::fs::remove_file(wt.join(".gitmodules")).unwrap();
    let st = Command::new("mkfifo").arg(wt.join(".gitmodules")).status();
    if !st.is_ok_and(|s| s.success()) {
        eprintln!("skipped: no mkfifo");
        return;
    }
    for args in [
        &["submit", "1", "core/thing"][..],
        &["wt", "rm", "core/thing", "--force"],
    ] {
        r.ok(&r.main, &["add", "thing"]);
        let mut c = Command::new(bin5w());
        c.args(args)
            .current_dir(&r.main)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        env(&mut c, &r.root);
        let done = within(10, &mut c).is_some();
        assert!(done, "5w {args:?} hung on a FIFO at .gitmodules");
    }
}

#[test]
fn a_conflicted_submodule_is_one_submodule_and_wt_rm_force_removes_it_first_time() {
    let (r, wt, _) = worktree_with_submodule("conflictsub");
    let gitlink = |dir: &std::path::Path, sha: &str| {
        r.git(
            dir,
            &["update-index", "--cacheinfo", &format!("160000,{sha},sub")],
        );
        r.git(dir, &["commit", "-qm", "sub moves"]);
    };
    // The trunk and the branch move the submodule to different commits.
    gitlink(&r.main, &"2".repeat(40));
    gitlink(&wt, &"3".repeat(40));
    let mut c = Command::new("git");
    c.args(["merge", "main"]).current_dir(&wt);
    env(&mut c, &r.root);
    assert!(!c.output().unwrap().status.success(), "no conflict");
    let stages = r.git(&wt, &["ls-files", "--stage", "sub"]);
    assert!(stages.lines().count() >= 2, "{stages}");
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(err.contains("uncommitted"), "{err}");
    let out = r.ok(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(out.contains("dropped 1 submodule"), "{out}");
    assert!(!wt.exists());
}

#[test]
fn the_force_hint_quotes_a_branch_name_a_shell_would_read() {
    let (r, wt, _) = worktree_with_submodule("hintbranch");
    let odd = "core/t$(touch)`id`";
    r.git(&wt, &["branch", "-m", "core/thing", odd]);
    std::fs::write(wt.join("sub/u"), "x\n").unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", odd]);
    assert!(
        err.contains("submodule sub") && err.contains("`5w wt rm 'core/t$(touch)`id`' --force`"),
        "{err}"
    );
    // A plain name still gets the command.
    r.git(&wt, &["branch", "-m", odd, "core/plain"]);
    let err = r.refuses(&r.main, &["wt", "rm", "core/plain"]);
    assert!(err.contains("`5w wt rm core/plain --force`"), "{err}");
}

#[test]
fn ship_sync_takes_an_honest_submodule_at_a_path_that_is_not_utf8() {
    use std::ffi::OsString;
    let r = Repo::new("rawsync");
    let up = r.root.join("up");
    std::fs::create_dir_all(&up).unwrap();
    r.git(&up, &["init", "-q", "-b", "main"]);
    r.commit_in(&up, "f", "1\n");
    let name = raw_path(b"bad\xff");
    let gitos = |dir: &std::path::Path, args: &[OsString]| {
        let mut c = Command::new("git");
        c.args(["-c", "protocol.file.allow=always"])
            .args(args)
            .current_dir(dir);
        env(&mut c, &r.root);
        let o = c.output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    let os = |v: &[&std::ffi::OsStr]| v.iter().map(|s| s.to_os_string()).collect::<Vec<_>>();
    gitos(
        &r.main,
        &os(&[
            "submodule".as_ref(),
            "add".as_ref(),
            "-q".as_ref(),
            up.as_os_str(),
            name.as_os_str(),
        ]),
    );
    r.git(&r.main, &["commit", "-qm", "add sub"]);
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    gitos(
        &wt,
        &os(&[
            "submodule".as_ref(),
            "update".as_ref(),
            "-q".as_ref(),
            "--init".as_ref(),
            name.as_os_str(),
        ]),
    );
    r.commit_in(&wt, "h", "branch\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    // The trunk moves, so ship rebases: git looks inside the submodule for it.
    r.commit_in(&r.main, "k", "trunk\n");
    r.ok(&r.main, &["ship", "f/a", "--sync"]);
    assert!(r.main.join("h").exists());
}

#[test]
fn a_message_naming_a_path_in_a_directory_git_cannot_open_prints_no_raw_escape() {
    let (r, wt) = planted("rawesc", "e\x1b[31mRED");
    let dir = wt.join("e\x1b[31mRED");
    std::fs::create_dir_all(&dir).unwrap();
    r.git(&dir, &["init", "-q", "-b", "main"]);
    // Its git directory kept where git keeps it, a gitfile in its place.
    let gd = r.git(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    let kept = std::path::Path::new(&gd)
        .join("modules")
        .join("e\x1b[31mRED");
    std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
    std::fs::rename(dir.join(".git"), &kept).unwrap();
    std::fs::write(dir.join(".git"), format!("gitdir: {}\n", kept.display())).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let o = r.cli(&r.main, &["wt", "rm", "core/thing", "--force"]);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{err}");
    assert!(
        err.chars().all(|c| !c.is_control() || c == '\n'),
        "a raw control character: {err:?}"
    );
}

#[test]
fn ship_refuses_what_its_removal_would_before_the_trunk_moves() {
    // An ignored submodule's files, and commits no remote has, are not what
    // submit reads — but the removal at the end of ship refuses both.
    for (what, ignore) in [
        ("uncommitted or untracked files", "all"),
        ("uncommitted or untracked files", "dirty"),
        ("uncommitted or untracked files", "untracked"),
        ("commits no remote has", "none"),
    ] {
        let (r, wt, _) = worktree_with_submodule(&format!("shipblock{ignore}"));
        r.ok(&r.main, &["add", "thing"]);
        r.commit_in(&wt, "thing.txt", "done\n");
        let sub = wt.join("sub");
        r.git(&wt, &["config", "submodule.sub.ignore", ignore]);
        if what.starts_with("commits") {
            r.commit_in(&sub, "f", "2\n");
            r.git(&wt, &["commit", "-qam", "bump sub"]);
        } else {
            std::fs::write(sub.join("build.o"), "x\n").unwrap();
        }
        let trunk = r.git(&r.main, &["rev-parse", "main"]);
        let err = r.refuses(&r.main, &["ship", "--force", "core/thing"]);
        assert!(
            err.contains("submodule sub") && err.contains(what),
            "{ignore}: {err}"
        );
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk, "{ignore}");
        assert!(wt.exists());
    }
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
    // Submitted as a planted branch it is refused: the event would name it. A
    // dash name is an unknown flag there.
    let e = r.refuses(&r.main, &["submit", "1", "--force"]);
    assert!(e.contains("unknown flag --force for submit"), "{e}");
    r.git(&r.main, &["update-ref", "refs/heads/@", "HEAD"]);
    let e = r.refuses(&r.main, &["submit", "1", "@"]);
    assert!(e.contains("not a valid branch name"), "{e}");
    assert_eq!(r.git(&r.main, &["for-each-ref", "refs/5w"]), "");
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

/// A PATH whose git, the first time its arguments end in `call`, moves the
/// directory `dir` aside and leaves a symlink to `victim` in its place: the
/// swap a caller races for, made at a known moment.
fn swapping_git(r: &Repo, call: &str, dir: &Path, victim: &Path) -> String {
    let (path, _) = recording_git(&r.root);
    let script = r.root.join("recording-git/git");
    let (d, v) = (dir.display(), victim.display());
    let text = std::fs::read_to_string(&script).unwrap().replace(
        "\nexec ",
        &format!(
            "\ncase \"$*\" in *{call}) [ -L '{d}' ] || {{ mv '{d}' '{d}.real'; ln -s '{v}' '{d}'; }};; esac\nexec "
        ),
    );
    write_script(&script, &text);
    path
}

fn cli_on(r: &Repo, path: &str, args: &[&str]) -> std::process::Output {
    let mut c = Command::new(bin5w());
    c.args(args).current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("PATH", path).output().unwrap()
}

/// The swap of `swapping_git` was made: if not, what 5w said tells why.
fn swapped(wt: &Path, o: &Output) {
    assert!(
        wt.is_symlink(),
        "no swap was made ({}): {}{}",
        o.status,
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
}

/// #202: the worktree directory swapped for a symlink once it was checked, here
/// when git is asked about the first link made: the second goes nowhere else.
#[test]
fn a_worktree_swapped_for_a_symlink_mid_link_has_no_link_made_outside() {
    let r = Repo::new("swap-link");
    for f in [".worktree-links", "one", "two"] {
        std::fs::write(r.main.join(f), "one\ntwo\n").unwrap();
    }
    let victim = r.root.join("victim");
    std::fs::create_dir(&victim).unwrap();
    r.git(
        &r.main,
        &["worktree", "add", "-q", "-b", "s/a", "../wt/s-a"],
    );
    let wt = r.wt("s/a");
    let path = swapping_git(&r, "one", &wt, &victim);
    let o = cli_on(&r, &path, &["wt", "link", "s/a"]);
    swapped(&wt, &o);
    assert_eq!(std::fs::read_dir(&victim).unwrap().count(), 0);
}

/// The same moment in `wt new`, with the install command after it.
#[test]
fn a_worktree_swapped_for_a_symlink_mid_run_has_no_install_run_outside() {
    let r = Repo::new("swap-install");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let cfg = format!("{cfg}\n[worktrees]\ninstall = \"touch planted\"\n");
    r.commit_in(&r.main, ".5w.toml", &cfg);
    for f in [".worktree-links", "one"] {
        std::fs::write(r.main.join(f), "one\n").unwrap();
    }
    let victim = r.root.join("victim");
    std::fs::create_dir(&victim).unwrap();
    let wt = r.root.join("wt/s-a");
    let path = swapping_git(&r, "one", &wt, &victim);
    let o = cli_on(&r, &path, &["wt", "new", "s/a", "--install"]);
    swapped(&wt, &o);
    assert_eq!(std::fs::read_dir(&victim).unwrap().count(), 0);
    assert!(!o.status.success());
}

/// Hardened, the link patterns come from git config, read once the removal's
/// checks are done.
#[test]
fn a_worktree_swapped_for_a_symlink_mid_removal_has_no_link_removed_outside() {
    let r = Repo::new("swap-unlink");
    std::fs::write(r.main.join("one"), "x\n").unwrap();
    r.git(&r.main, &["config", "5w.link", "one"]);
    allowlist(&r, &[r.main.to_str().unwrap()]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let wt = r.wt("s/a");
    assert!(wt.join("one").is_symlink());
    let victim = r.root.join("victim");
    std::fs::create_dir(&victim).unwrap();
    std::os::unix::fs::symlink(r.main.join("one"), victim.join("one")).unwrap();
    let path = swapping_git(&r, "5w.link", &wt, &victim);
    let o = cli_on(&r, &path, &["wt", "rm", "s/a", "--force"]);
    swapped(&wt, &o);
    assert!(victim.join("one").is_symlink(), "removed outside");
}

/// Two directories to install in, and the first run swaps the second for a
/// symlink: that one's command runs nowhere rather than outside.
#[test]
fn an_install_directory_swapped_by_the_command_before_it_is_not_entered() {
    let r = Repo::new("swap-marker");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let victim = r.root.join("victim");
    std::fs::create_dir(&victim).unwrap();
    let cfg = format!(
        "{cfg}\n[worktrees]\ninstall = \"touch planted; mv ../b ../b.real; ln -s '{}' ../b\"\ninstall_marker = \"mark\"\n",
        victim.display()
    );
    r.commit_in(&r.main, ".5w.toml", &cfg);
    for d in ["a", "b"] {
        std::fs::create_dir(r.main.join(d)).unwrap();
        r.commit_in(&r.main, &format!("{d}/mark"), "x\n");
    }
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let wt = r.wt("s/a");
    let err = r.refuses(&r.main, &["wt", "install", "s/a"]);
    assert!(err.contains("through no symlink"), "{err}");
    assert!(wt.join("a/planted").exists() && wt.join("b").is_symlink());
    assert_eq!(std::fs::read_dir(&victim).unwrap().count(), 0);
}

/// A directory above a link swapped for a symlink since: the link of that name
/// outside is not the worktree's to remove.
#[test]
fn a_link_reached_through_a_symlinked_parent_is_not_removed() {
    let r = Repo::new("unlinkparent");
    std::fs::create_dir(r.main.join("d")).unwrap();
    std::fs::write(r.main.join("d/one"), "x\n").unwrap();
    std::fs::write(r.main.join(".worktree-links"), "d/one\n").unwrap();
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let wt = r.wt("s/a");
    assert!(wt.join("d/one").is_symlink());
    let victim = r.root.join("victim");
    std::fs::rename(wt.join("d"), &victim).unwrap();
    std::os::unix::fs::symlink(&victim, wt.join("d")).unwrap();
    r.ok(&r.main, &["wt", "rm", "s/a", "--force"]);
    assert!(victim.join("one").is_symlink(), "removed outside");
}

/// #220: a branch a `rebase --update-refs` is to rewrite is checked out nowhere
/// and may be empty, but the rebase cannot finish without its ref.
#[test]
fn prune_keeps_a_branch_a_stacked_rebase_is_to_update() {
    let r = Repo::new("pruneupdaterefs");
    r.ok(&r.main, &["wt", "new", "b/p"]);
    let b = r.wt("b/p");
    r.commit_in(&b, "a.txt", "a\n");
    r.git(&b, &["branch", "a/p"]);
    r.git(&r.main, &["merge", "-q", "--ff-only", "a/p"]);
    r.commit_in(&b, "b.txt", "b\n");
    r.git(
        &b,
        &[
            "-c",
            "sequence.editor=sed -i 1s/pick/edit/",
            "rebase",
            "-qi",
            "--update-refs",
            "HEAD~2",
        ],
    );
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(
        out.contains("kept a/p — a rebase or bisect is in progress on it"),
        "{out}"
    );
    r.git(&r.main, &["rev-parse", "--verify", "-q", "refs/heads/a/p"]);
    r.git(&b, &["rebase", "--continue"]);
}

/// A repository nested in `wt` at `rel`, with a commit of its own that exists nowhere else.
fn embedded_repo(r: &Repo, wt: &std::path::Path, rel: &str) {
    let d = wt.join(rel);
    std::fs::create_dir_all(&d).unwrap();
    r.git(&d, &["init", "-q", "-b", "main"]);
    r.commit_in(&d, "mine", "local work\n");
}

/// A worktree `core/thing` that git-ignores `ignore` (committed), so an
/// embedded repository there is something plain `git status` does not list.
fn worktree_ignoring(name: &str, ignore: &str) -> (Repo, std::path::PathBuf) {
    let r = Repo::new(name);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.commit_in(&wt, ".gitignore", ignore);
    (r, wt)
}

#[test]
fn plain_wt_rm_refuses_an_ignored_embedded_repository_and_force_discards_it() {
    let (r, wt) = worktree_ignoring("ignemb", "emb/\nvendor/\n");
    embedded_repo(&r, &wt, "emb");
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(
        err.contains("emb/") && err.contains("embedded repository") && err.contains("--force"),
        "{err}"
    );
    assert!(!err.trim_end().contains('\n'), "{err}");
    assert!(wt.join("emb/.git/HEAD").exists(), "deleted: {err}");
    // Nested below an ignored directory, and a gitfile rather than a directory.
    let kept = r.root.join("kept-git-dir");
    std::fs::create_dir_all(wt.join("vendor")).unwrap();
    r.git(
        &wt,
        &[
            "init",
            "-q",
            "--separate-git-dir",
            kept.to_str().unwrap(),
            "vendor/x",
        ],
    );
    assert!(wt.join("vendor/x/.git").is_file());
    std::fs::remove_dir_all(wt.join("emb")).unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(err.contains("vendor/x/"), "{err}");
    assert!(wt.exists());
    assert!(err.contains("move it out of the worktree"), "{err}");
    // Ship and prune refuse it too, naming the repository.
    r.ok(&r.main, &["add", "thing"]);
    let ship = r.refuses(&r.main, &["ship", "--force", "core/thing"]);
    assert!(ship.contains("embedded repository vendor/x/"), "{ship}");
    r.git(&wt, &["rebase", "-q", "main"]);
    r.git(&r.main, &["merge", "-q", "--ff-only", "core/thing"]);
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(
        out.contains("kept") && out.contains("embedded repository vendor/x/"),
        "{out}"
    );
    assert!(wt.exists());
    // Moved out, it goes; --force stays an explicit discard.
    std::fs::remove_dir_all(wt.join("vendor/x")).unwrap();
    std::fs::remove_dir_all(&kept).unwrap();
    embedded_repo(&r, &wt, "emb");
    r.ok(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(!wt.exists());
}

#[test]
fn plain_wt_rm_refuses_an_ignored_former_submodule_with_its_history_in_tree() {
    let (r, wt, _) = in_tree_history("ignsub", true);
    std::fs::write(wt.join("sub/unpushed"), "x\n").unwrap();
    r.git(&wt, &["rm", "-q", "--cached", "sub"]);
    r.commit_in(&wt, ".gitignore", "cache/\nsub/\n");
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(
        err.contains("embedded repository sub/") && !err.trim_end().contains('\n'),
        "{err}"
    );
    assert!(wt.join("sub/.git/HEAD").exists() && wt.join("sub/unpushed").exists());
}

#[test]
fn ship_with_discard_ignored_removes_the_worktree_and_the_repository_embedded_in_it() {
    let (r, wt) = worktree_ignoring("ignship", "emb/\n");
    embedded_repo(&r, &wt, "emb");
    r.ok(&r.main, &["add", "thing"]);
    let err = r.refuses(&r.main, &["ship", "--force", "core/thing"]);
    assert!(err.contains("--discard-ignored"), "{err}");
    r.ok(
        &r.main,
        &[
            "ship",
            "--force",
            "--sync",
            "core/thing",
            "--discard-ignored",
        ],
    );
    assert!(!wt.exists());
    assert_eq!(r.git(&r.main, &["branch", "--list", "core/thing"]), "");
}

/// Moved out, a former submodule whose `.git` is a gitfile leaves its commits
/// behind, in the git directory that goes with the worktree.
#[test]
fn a_former_submodule_kept_in_the_worktrees_git_directory_is_not_to_be_moved_out() {
    let (r, wt, _) = worktree_with_submodule("ignsubkept");
    r.commit_in(&wt.join("sub"), "unpushed", "x\n");
    r.git(&wt, &["rm", "-q", "--cached", "sub"]);
    r.commit_in(&wt, ".gitignore", "cache/\nsub/\n");
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(
        err.contains("embedded repository sub/ (its commits are in this worktree's own git")
            && err.contains("push them")
            && !err.contains("move it out"),
        "{err}"
    );
    assert!(wt.join("sub/unpushed").exists());
    // Named once, by its files; and an explicit discard discards it.
    assert!(!err.contains("modules/sub"), "{err}");
    r.ok(&r.main, &["add", "thing"]);
    let ship = ["ship", "--force", "--sync", "core/thing"];
    let err = r.refuses(&r.main, &ship);
    assert!(err.contains("embedded repository sub/ (its"), "{err}");
    r.ok(&r.main, &[&ship[..], &["--discard-ignored"]].concat());
    assert!(!wt.exists());
}

/// So does one whose git directory is elsewhere in the worktree. Each of several
/// is named with its own way out, five at most.
#[test]
fn several_embedded_repositories_are_listed_each_with_its_way_out() {
    let (r, wt) = worktree_ignoring("ignseveral", "ign/\n");
    embedded_repo(&r, &wt, "ign/a");
    let kept = wt.join("ign/kept");
    r.git(
        &wt,
        &[
            "init",
            "-q",
            "--separate-git-dir",
            kept.to_str().unwrap(),
            "ign/x",
        ],
    );
    r.commit_in(&wt.join("ign/x"), "mine", "local work\n");
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(
        err.contains("embedded repositories ign/a/ (move it out of the worktree), ign/x/ (its")
            && err.contains("in another directory of this worktree and go with it: push them")
            && err.contains("to discard them"),
        "{err}"
    );
    for i in 0..5 {
        embedded_repo(&r, &wt, &format!("ign/b{i}"));
    }
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(err.contains("(+2 more)"), "{err}");
}

/// #258: what git's status does not list as a repository.
#[test]
fn plain_wt_rm_and_ship_refuse_a_nested_repository_status_does_not_list() {
    let (r, wt) = worktree_ignoring("nestedunlisted", "ign/\n");
    r.ok(&r.main, &["add", "thing"]);
    std::fs::create_dir_all(wt.join("tracked")).unwrap();
    r.commit_in(&wt, "tracked/f", "1\n");
    let refused = |what: &str| {
        for args in [
            &["wt", "rm", "core/thing"][..],
            &["ship", "--force", "core/thing"],
        ] {
            let err = r.refuses(&r.main, args);
            assert!(err.contains(what), "{args:?}: {err}");
        }
    };

    // A `.git` beside files the worktree tracks: status is empty.
    let git = wt.join("tracked/.git");
    r.git(&wt, &["init", "-q", "-b", "main", "tracked"]);
    assert_eq!(r.git(&wt, &["status", "--porcelain", "--ignored"]), "");
    refused("embedded repository tracked/ (its .git is beside files the worktree tracks: move");
    // Empty, it is no repository.
    std::fs::remove_dir_all(&git).unwrap();
    std::fs::create_dir(&git).unwrap();

    // One git cannot read, its objects there.
    embedded_repo(&r, &wt, "ign/broken");
    std::fs::remove_file(wt.join("ign/broken/.git/HEAD")).unwrap();
    refused("embedded repository ign/broken/ (move it out");
    std::fs::remove_dir_all(wt.join("ign/broken")).unwrap();

    // A bare one that names itself its git directory.
    r.git(&wt, &["init", "-q", "--bare", "ign/self"]);
    std::fs::write(wt.join("ign/self/.git"), "gitdir: .\n").unwrap();
    refused("embedded repository ign/self/ (");
    std::fs::remove_dir_all(wt.join("ign/self")).unwrap();

    // Whatever its `.git` is: a FIFO is not opened.
    std::fs::create_dir_all(wt.join("ign/fifo")).unwrap();
    let mut c = Command::new("mkfifo");
    assert!(c.arg(wt.join("ign/fifo/.git")).status().unwrap().success());
    refused("embedded repository ign/fifo/ (move it out");
    std::fs::remove_dir_all(wt.join("ign/fifo")).unwrap();

    // A bare one, unless its files are the project's own.
    r.git(&wt, &["init", "-q", "--bare", "ign/bare"]);
    refused("embedded repository ign/bare/ (a bare repository: move it out");
    // Without the empty directories a copy drops, and without what git reads first.
    std::fs::remove_dir_all(wt.join("ign/bare/refs")).unwrap();
    std::fs::remove_file(wt.join("ign/bare/HEAD")).unwrap();
    refused("embedded repository ign/bare/ (a bare");
    // `wt prune` asks the same.
    r.git(&wt, &["rebase", "-q", "main"]);
    r.git(&r.main, &["merge", "-q", "--ff-only", "core/thing"]);
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(out.contains("embedded repository ign/bare/"), "{out}");
    std::fs::remove_dir_all(wt.join("ign")).unwrap();
    r.git(&wt, &["init", "-q", "--bare", "fixture"]);
    std::fs::write(wt.join("fixture/refs/keep"), "").unwrap();
    std::fs::write(wt.join("fixture/objects/keep"), "").unwrap();
    r.git(&wt, &["add", "-f", "fixture"]);
    r.git(&wt, &["commit", "-qm", "a bare repository to test with"]);
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(!wt.exists());
}

/// #258: nor one the ignore rules of a submodule hide.
#[test]
fn plain_wt_rm_refuses_a_repository_ignored_inside_a_submodule() {
    let (r, wt, _) = worktree_with_submodule("nestedinsub");
    let sub = wt.join("sub");
    let ignore = std::path::PathBuf::from(r.git(
        &sub,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ],
    ));
    std::fs::create_dir_all(ignore.parent().unwrap()).unwrap();
    std::fs::write(&ignore, "hidden/\n").unwrap();
    embedded_repo(&r, &sub, "hidden");
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(
        err.contains("embedded repository sub/hidden/ (move it out"),
        "{err}"
    );
    assert!(sub.join("hidden/mine").exists());
    std::fs::remove_dir_all(sub.join("hidden")).unwrap();
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
}

/// `worktree_with_submodule`, `sub` given a commit no remote has and then removed with
/// `git rm`; and the git directory that leaves in the worktree's own.
fn removed_submodule(name: &str) -> (Repo, std::path::PathBuf, std::path::PathBuf) {
    let (r, wt, _) = worktree_with_submodule(name);
    r.commit_in(&wt.join("sub"), "f", "2\n");
    r.git(&wt, &["commit", "-qam", "bump sub"]);
    r.git(&wt, &["rm", "-q", "sub"]);
    r.git(&wt, &["commit", "-qm", "drop sub"]);
    r.ok(&r.main, &["add", "thing"]);
    let gd = r.git(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    let left = std::path::PathBuf::from(gd).join("modules/sub");
    assert!(left.join("HEAD").exists());
    (r, wt, left)
}

/// #258: `git rm` of a submodule leaves its git directory in the worktree's own.
#[test]
fn a_removed_submodules_commits_no_remote_has_are_not_deleted_with_the_worktree() {
    let (r, wt, left) = removed_submodule("subremoved");
    for args in [
        &["wt", "rm", "core/thing"][..],
        &["ship", "--force", "core/thing"],
    ] {
        let err = r.refuses(&r.main, args);
        assert!(
            err.contains("modules/sub (a submodule no longer checked out left it, with commits"),
            "{args:?}: {err}"
        );
    }
    // Pushed as the refusal says, they are safe, and it goes.
    let gd = format!("--git-dir={}", left.display());
    let push = [
        "--work-tree=.",
        "push",
        "-q",
        "origin",
        "HEAD:refs/heads/keep",
    ];
    r.git(&wt, &[&[gd.as_str()][..], &push].concat());
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(!wt.exists());

    // Discarded, it goes too.
    let (r, wt, _) = removed_submodule("subremovedforce");
    r.ok(&r.main, &["wt", "rm", "core/thing", "--force"]);
    assert!(!wt.exists());
    let (r, wt, _) = removed_submodule("subremovedship");
    let ship = [
        "ship",
        "--force",
        "--sync",
        "core/thing",
        "--discard-ignored",
    ];
    r.ok(&r.main, &ship);
    assert!(!wt.exists());
}

/// #258: so does `deinit`, for a submodule still in the index; nor does one git cannot
/// read go unasked, one inside another's, or a bare one, but for a disposable name.
#[test]
fn what_a_deinitialised_submodule_leaves_is_asked_about() {
    let (r, wt, _) = worktree_with_submodule("subdeinit");
    r.commit_in(&wt.join("sub"), "f", "2\n");
    r.git(&wt, &["commit", "-qam", "bump sub"]);
    r.git(&wt, &["submodule", "--quiet", "deinit", "-f", "sub"]);
    let rm = ["wt", "rm", "core/thing"];
    let err = r.refuses(&r.main, &rm);
    assert!(err.contains("modules/sub (a submodule no longer"), "{err}");
    let gd = r.git(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    let left = std::path::PathBuf::from(gd).join("modules/sub");
    let inner = left.join("modules/inner");
    r.git(&wt, &["init", "-q", "--bare", inner.to_str().unwrap()]);
    std::fs::remove_file(inner.join("HEAD")).unwrap();
    let err = r.refuses(&r.main, &rm);
    assert!(
        err.contains("modules/sub/modules/inner (a submodule")
            && err.contains("git cannot read it"),
        "{err}"
    );
    std::fs::remove_dir_all(&left).unwrap();
    // `target` is disposable by default.
    let exclude = r.git(
        &wt,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ],
    );
    std::fs::write(&exclude, "target/\nother/\n").unwrap();
    r.git(&wt, &["init", "-q", "--bare", "other/bare"]);
    r.git(&wt, &["init", "-q", "--bare", "target/bare"]);
    let err = r.refuses(&r.main, &rm);
    assert!(
        err.contains("embedded repository other/bare/ (") && !err.contains("target/bare"),
        "{err}"
    );
    std::fs::remove_dir_all(wt.join("other")).unwrap();
    r.ok(&r.main, &rm);
    assert!(!wt.exists());
}

/// #258: what looks like such a directory and has nothing to lose stops nothing.
#[test]
fn a_submodule_named_objects_or_never_committed_to_does_not_stop_wt_rm() {
    let r = Repo::new("subobjects");
    let up = r.root.join("up");
    std::fs::create_dir_all(&up).unwrap();
    r.git(&up, &["init", "-q", "-b", "main"]);
    r.commit_in(&up, "f", "1\n");
    let allow = ["-c", "protocol.file.allow=always", "submodule"];
    let add = ["add", "-q", up.to_str().unwrap()];
    for at in ["objects", "vendor/objects"] {
        r.git(&r.main, &[&allow[..], &add, &[at]].concat());
    }
    r.git(&r.main, &["commit", "-qm", "add submodules"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.git(&wt, &[&allow[..], &["update", "-q", "--init"]].concat());
    let gd = r.git(&wt, &["rev-parse", "--path-format=absolute", "--git-dir"]);
    let unborn = format!("{gd}/modules/unborn");
    r.git(&wt, &["init", "-q", "--bare", &unborn]);
    r.ok(&r.main, &["wt", "rm", "core/thing"]);
    assert!(!wt.exists());
}

#[test]
fn a_linked_worktree_nested_in_a_worktree_is_to_be_moved_with_git() {
    let (r, wt) = worktree_ignoring("ignlinked", "nested/\n");
    let at = wt.join("nested/x");
    r.git(
        &r.main,
        &["worktree", "add", "-q", "-b", "s/x", at.to_str().unwrap()],
    );
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(
        err.contains("nested/x/ (a linked worktree: `git worktree move`"),
        "{err}"
    );
    assert!(at.join("README").exists());
}

#[test]
fn an_embedded_repository_is_named_escaped() {
    let (r, wt) = worktree_ignoring("ignescaped", "e*/\n");
    embedded_repo(&r, &wt, "e\u{202e}\x1b[2K'x;y");
    let err = r.refuses(&r.main, &["wt", "rm", "core/thing"]);
    assert!(err.contains("embedded repository"), "{err}");
    assert!(
        err.chars().all(|c| !c.is_control() || c == '\n') && !err.contains('\u{202e}'),
        "{err}"
    );
    assert!(!err.contains("';"), "{err}");
    assert!(wt.exists());
}

#[test]
fn the_dirty_refusal_hint_is_one_command_for_every_branch_name() {
    for (i, branch) in [
        "core/a;b", "core/a$b", "core/a`b", "core/a&b", "core/a'b", "core/a(b",
    ]
    .into_iter()
    .enumerate()
    {
        let r = Repo::new(&format!("dirtyhint{i}"));
        r.ok(&r.main, &["wt", "new", branch]);
        let wt = r.wt(branch);
        std::fs::write(wt.join("loose"), "x\n").unwrap();
        let err = r.refuses(&r.main, &["wt", "rm", branch]);
        assert!(err.contains("uncommitted or untracked"), "{branch}: {err}");
        assert!(
            !err.contains(&format!("rm {branch}")) && err.contains("--force"),
            "{branch}: {err}"
        );
        assert!(wt.exists(), "{branch}");
    }
    // A plain name keeps its command.
    let r = Repo::new("dirtyhintplain");
    r.ok(&r.main, &["wt", "new", "core/ok"]);
    std::fs::write(r.wt("core/ok").join("loose"), "x\n").unwrap();
    let err = r.refuses(&r.main, &["wt", "rm", "core/ok"]);
    assert!(err.contains("`5w wt rm core/ok --force`"), "{err}");
}

#[test]
fn a_submodule_gitfile_over_the_cap_is_refused_unread_before_a_rebase() {
    let (r, wt, _) = worktree_with_submodule("gitfilecap");
    r.ok(&r.main, &["add", "thing"]);
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.commit_in(&r.main, "k", "trunk\n");
    // The gitfile git kept, padded past 1 MB: a line git would read, if it read it.
    let dotgit = wt.join("sub/.git");
    let mut text = std::fs::read(&dotgit).unwrap();
    assert!(text.starts_with(b"gitdir: "));
    text.extend(std::iter::repeat_n(b'\n', (1 << 20) + 1));
    std::fs::write(&dotgit, &text).unwrap();
    let err = r.refuses(&r.main, &["ship", "core/thing", "--sync"]);
    assert!(
        err.contains("submodule sub") && err.contains("over 1 MB"),
        "{err}"
    );
    assert!(!err.trim_end().contains('\n'), "{err}");
    // Trimmed back to what git wrote, it is read.
    text.truncate(text.len() - ((1 << 20) + 1));
    std::fs::write(&dotgit, &text).unwrap();
    r.ok(&r.main, &["ship", "core/thing", "--sync"]);
}

// --- wt rebase and wt unstage: a worktree's git directory, for a caller who cannot write it ---

fn tip_of(r: &Repo, branch: &str) -> String {
    r.git(&r.main, &["rev-parse", &format!("refs/heads/{branch}")])
}

fn harden(r: &Repo) {
    allowlist(r, &[r.main.to_str().unwrap()]);
}

/// A hardened repository whose branch `s/r` and trunk both changed `README`, the
/// branch in the first of its two commits.
fn conflicted(name: &str) -> (Repo, PathBuf) {
    let r = Repo::new(name);
    r.ok(&r.main, &["wt", "new", "s/r"]);
    let wt = r.wt("s/r");
    r.commit_in(&wt, "README", "ours\n");
    r.commit_in(&wt, "own", "own\n");
    r.commit_in(&r.main, "README", "theirs\n");
    harden(&r);
    (r, wt)
}

/// `conflicted`, with its rebase stopped at the conflict.
fn stopped(name: &str) -> (Repo, PathBuf) {
    let (r, wt) = conflicted(name);
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(
        err.contains("in conflict: README; edit them in")
            && err.contains("`5w wt rebase s/r --continue`")
            && err.contains("`5w wt rebase s/r --abort`"),
        "{err}"
    );
    (r, wt)
}

#[test]
fn wt_rebase_replays_a_branch_on_the_trunk_where_its_git_directory_is_read_only() {
    let r = Repo::new("rebase-clean");
    r.ok(&r.main, &["add", "code"]);
    r.ok(&r.main, &["wt", "new", "work/task-1"]);
    let wt = r.wt("work/task-1");
    r.commit_in(&wt, "a", "a\n");
    r.commit_in(&wt, "b", "b\n");
    r.commit_in(&r.main, "trunk", "t\n");
    harden(&r);
    let before = tip_of(&r, "work/task-1");
    {
        // As the caller has it: git cannot, and neither can a 5w run in there.
        let _ro = [
            ReadOnly::new(r.main.join(".git/worktrees/work-task-1")),
            ReadOnly::new(r.main.join(".git/worktrees")),
        ];
        git_may_conflict(&r, &wt, &["rebase", "main"]);
        assert_eq!(tip_of(&r, "work/task-1"), before);
        let err = r.refuses(&r.main, &["wt", "rebase", "work/task-1"]);
        assert!(
            err.contains("cannot be written")
                && err.contains("run `5w wt rebase work/task-1` where it can be"),
            "{err}"
        );
        assert_eq!(tip_of(&r, "work/task-1"), before);
    }
    let out = r.ok(&r.main, &["wt", "rebase", "work/task-1"]);
    let now = tip_of(&r, "work/task-1");
    assert!(
        out.contains("2 commit(s)")
            && out.contains(&now[..12])
            && out.contains(&before[..12])
            && out.contains("5w submit 1 work/task-1"),
        "{out}"
    );
    assert_eq!(out.trim().lines().count(), 1, "{out}");
    assert_eq!(r.git(&wt, &["rev-parse", "HEAD~2"]), tip_of(&r, "main"));
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    assert_eq!(
        r.git(&wt, &["symbolic-ref", "HEAD"]),
        "refs/heads/work/task-1"
    );
    assert!(wt.join("trunk").exists() && wt.join("b").exists());
    // Inside the worktree, with nothing to do.
    let out = r.ok(&wt, &["wt", "rebase"]);
    assert!(out.contains("already holds main"), "{out}");
    assert_eq!(tip_of(&r, "work/task-1"), now);
}

#[test]
fn wt_rebase_goes_onto_the_recorded_parent_and_past_one_landed_squashed() {
    let r = Repo::new("rebase-stack");
    r.ok(&r.main, &["add", "a"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    // Two commits on one line: replayed over their squash, the first conflicts.
    r.commit_in(&a, "f", "one\n");
    r.commit_in(&a, "f", "two\n");
    r.ok(&r.main, &["wt", "new", "s/b", "--from", "s/a"]);
    let b = r.wt("s/b");
    r.commit_in(&b, "g", "b\n");
    r.commit_in(&a, "late", "l\n");
    r.commit_in(&r.main, "trunk", "t\n");
    harden(&r);
    r.ok(&r.main, &["wt", "rebase", "s/b"]);
    assert_eq!(r.git(&b, &["rev-parse", "HEAD~1"]), tip_of(&r, "s/a"));
    assert!(!b.join("trunk").exists());
    r.ok(&a, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    // Behind the trunk by code, it lands as a commit the child does not hold,
    // from the very commit the child sits on.
    r.ok(&r.main, &["ship", "s/a", "--sync", "--squash"]);
    let before = tip_of(&r, "s/b");
    assert!(
        !git_may_conflict(&r, &b, &["rebase", "main"]),
        "the plain rebase was to conflict"
    );
    r.git(&b, &["rebase", "--abort"]);
    assert_eq!(tip_of(&r, "s/b"), before);
    let out = r.ok(&r.main, &["wt", "rebase", "s/b"]);
    assert!(out.contains("1 commit(s)"), "{out}");
    assert_eq!(r.git(&b, &["rev-parse", "HEAD~1"]), tip_of(&r, "main"));
    assert_eq!(r.git(&b, &["show", "HEAD:g"]), "b");
}

#[test]
fn wt_rebase_stops_at_a_conflict_and_continue_takes_the_resolution() {
    let (r, wt) = stopped("rebase-conflict");
    let before = tip_of(&r, "s/r");
    // The next run sees it, in the worktree or by name, and no other command
    // takes the worktree for free.
    for (cwd, args) in [
        (&r.main, vec!["wt", "rebase", "s/r"]),
        (&wt, vec!["wt", "rebase"]),
        (&r.main, vec!["wt", "unstage", "s/r"]),
        (&wt, vec!["wt", "unstage"]),
    ] {
        let err = r.refuses(cwd, &args);
        assert!(
            err.contains("mid-rebase") && err.contains("--continue") && err.contains("--abort"),
            "{args:?}: {err}"
        );
    }
    for (cwd, args) in [
        (&r.main, vec!["commit", "s/r", "-m", "m", "--all"]),
        (&wt, vec!["commit", "-m", "m", "--all"]),
    ] {
        let err = r.refuses(cwd, &args);
        assert!(
            err.contains("rebase") && err.contains("--continue"),
            "{err}"
        );
    }
    // Not resolved yet.
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r", "--continue"]);
    assert!(
        err.contains("README still holds the conflict's markers"),
        "{err}"
    );
    assert!(r.git(&wt, &["ls-files", "-u"]).contains("README"));
    // Resolved, with a file of its own; a marker of the file's own is no conflict.
    let text = "both\n>>>>>>> theirs\n";
    std::fs::write(wt.join("README"), text).unwrap();
    std::fs::write(wt.join("extra"), "e\n").unwrap();
    // An editor would fail the commit; none is opened.
    r.git(&r.main, &["config", "core.editor", "false"]);
    let out = r.ok(&r.main, &["wt", "rebase", "s/r", "--continue"]);
    assert!(
        out.contains("2 commit(s)") && out.contains(&before[..12]),
        "{out}"
    );
    assert_eq!(r.git(&wt, &["rev-parse", "HEAD~2"]), tip_of(&r, "main"));
    assert_eq!(r.git(&wt, &["show", "HEAD~1:README"]), text.trim_end());
    assert_eq!(r.git(&wt, &["show", "HEAD~1:extra"]), "e");
    assert_eq!(
        r.git(&wt, &["log", "-2", "--format=%s"]),
        "edit own\nedit README"
    );
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    assert_eq!(r.git(&wt, &["symbolic-ref", "HEAD"]), "refs/heads/s/r");
    let err = r.refuses(&wt, &["wt", "rebase", "--continue"]);
    assert!(err.contains("no rebase is under way"), "{err}");
}

#[test]
fn wt_rebase_continue_takes_a_deletion_and_stops_again_at_the_next_conflict() {
    let r = Repo::new("rebase-twice");
    r.commit_in(&r.main, "gone", "1\n");
    r.ok(&r.main, &["wt", "new", "s/r"]);
    let wt = r.wt("s/r");
    r.commit_in(&wt, "gone", "2\n");
    r.commit_in(&wt, "README", "ours\n");
    r.git(&r.main, &["rm", "-q", "gone"]);
    r.git(&r.main, &["commit", "-qm", "drop gone"]);
    r.commit_in(&r.main, "README", "theirs\n");
    harden(&r);
    let err = r.refuses(&wt, &["wt", "rebase"]);
    assert!(err.contains("in conflict: gone;"), "{err}");
    std::fs::remove_file(wt.join("gone")).unwrap();
    // Its commit is left with no change, and git goes on to the next.
    let err = r.refuses(&wt, &["wt", "rebase", "--continue"]);
    assert!(err.contains("in conflict: README;"), "{err}");
    std::fs::write(wt.join("README"), "both\n").unwrap();
    let out = r.ok(&wt, &["wt", "rebase", "--continue"]);
    assert!(out.contains("1 commit(s)"), "{out}");
    assert!(!wt.join("gone").exists());
    assert_eq!(r.git(&wt, &["show", "HEAD:README"]), "both");
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
}

#[test]
fn wt_rebase_abort_puts_the_branch_back() {
    let (r, wt) = stopped("rebase-abort");
    let before = tip_of(&r, "s/r");
    std::fs::write(wt.join("README"), "half\n").unwrap();
    let out = r.ok(&r.main, &["wt", "rebase", "s/r", "--abort"]);
    assert!(out.contains(&before[..12]), "{out}");
    assert_eq!(tip_of(&r, "s/r"), before);
    assert_eq!(r.git(&wt, &["symbolic-ref", "HEAD"]), "refs/heads/s/r");
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_to_string(wt.join("README")).unwrap(),
        "ours\n"
    );
    for args in [["wt", "rebase", "--abort"], ["wt", "rebase", "--continue"]] {
        let err = r.refuses(&wt, &args);
        assert!(err.contains("no rebase is under way"), "{err}");
    }
    let err = r.refuses(&wt, &["wt", "rebase", "--abort", "--continue"]);
    assert!(err.contains("usage: 5w wt rebase"), "{err}");
}

#[test]
fn wt_rebase_and_unstage_refuse_unless_hardened_and_run_no_git() {
    let (r, wt) = conflicted("rebase-unhardened");
    std::fs::remove_file(r.root.join("config/5w/repos")).unwrap();
    let before = tip_of(&r, "s/r");
    let (path, log) = recording_git(&r.root);
    for args in [
        &["wt", "rebase", "s/r"][..],
        &["wt", "rebase", "--continue"],
        &["wt", "rebase", "--abort"],
        &["wt", "unstage"],
    ] {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&wt);
        env(&mut c, &r.root);
        c.env("PATH", &path);
        let err = refusal(&c.output().unwrap(), args);
        assert!(
            err.contains(&format!("5w wt {} runs only hardened", args[1])),
            "{err}"
        );
    }
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(calls, "", "git ran unhardened");
    assert_eq!(tip_of(&r, "s/r"), before);
    let help = r.ok(&wt, &["wt", "rebase", "--help"]);
    assert!(help.contains("unstage [<branch>]"), "{help}");
}

#[test]
fn wt_rebase_refuses_anything_but_a_clean_5w_worktree_on_a_branch_it_ships() {
    let (r, wt) = conflicted("rebase-where");
    let before = tip_of(&r, "s/r");
    for cwd in [&r.main, &wt] {
        for cmd in ["rebase", "unstage"] {
            let err = r.refuses(cwd, &["wt", cmd, "main"]);
            assert!(err.contains("is the primary checkout"), "{err}");
        }
    }
    let err = r.refuses(&r.main, &["wt", "rebase"]);
    assert!(err.contains("is the primary checkout"), "{err}");
    // The trunk in a worktree of its own, and a perennial branch.
    r.git(&r.main, &["switch", "-q", "-c", "side"]);
    r.git(&r.main, &["config", "git-town.perennial-branches", "keep"]);
    r.git(&r.main, &["branch", "keep"]);
    for (b, says) in [("main", "is the trunk"), ("keep", "is perennial")] {
        let at = r.root.join("wt").join(b);
        r.git(&r.main, &["worktree", "add", "-q", at.to_str().unwrap(), b]);
        let err = r.refuses(&wt, &["wt", "rebase", b]);
        assert!(err.contains(says), "{err}");
    }
    let err = r.refuses(&wt, &["wt", "rebase", "none"]);
    assert!(err.contains("no worktree holds none"), "{err}");
    for f in ["README", "new"] {
        std::fs::write(wt.join(f), "loose\n").unwrap();
        let err = r.refuses(&wt, &["wt", "rebase"]);
        assert!(
            err.contains("has uncommitted files in") && err.contains(&format!(": {f};")),
            "{err}"
        );
        match f {
            "new" => std::fs::remove_file(wt.join(f)).unwrap(),
            _ => std::fs::write(wt.join(f), "ours\n").unwrap(),
        }
    }
    r.git(&wt, &["switch", "-q", "--detach"]);
    let err = r.refuses(&wt, &["wt", "rebase"]);
    assert!(err.contains("detached HEAD"), "{err}");
    assert_eq!(tip_of(&r, "s/r"), before);
}

#[test]
fn wt_rebase_never_moves_a_submitted_or_accepted_commit() {
    let (r, wt) = conflicted("rebase-submitted");
    r.ok(&r.main, &["add", "code"]);
    r.ok(&wt, &["submit", "1"]);
    let before = tip_of(&r, "s/r");
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(
        err.contains("#1 is submitted on s/r")
            && err.contains("`5w ship s/r --sync`")
            && err.contains("`5w reject 1 <reason>` first"),
        "{err}"
    );
    r.ok(&r.main, &["reject", "1", "behind"]);
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(err.contains("in conflict: README"), "{err}");
    // Submitted while it is open: `--continue` moves it no more, `--abort` can.
    r.ok(&r.main, &["submit", "1", "s/r"]);
    std::fs::write(wt.join("README"), "both\n").unwrap();
    let err = r.refuses(&wt, &["wt", "rebase", "--continue"]);
    assert!(err.contains("#1 is submitted on s/r"), "{err}");
    r.ok(&wt, &["wt", "rebase", "--abort"]);
    r.ok(&r.main, &["accept", "1"]);
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(
        err.contains("#1 is accepted on s/r at") && err.contains("`5w open 1` first"),
        "{err}"
    );
    assert_eq!(tip_of(&r, "s/r"), before);
}

/// Runs the commands a `ship --sync` in conflict names, as they are written, and
/// ships what they leave.
fn ship_by_the_way_it_names(name: &str, accepted: bool) {
    let (r, wt) = conflicted(name);
    r.ok(&r.main, &["add", "code"]);
    r.ok(&wt, &["submit", "1"]);
    let free = match accepted {
        true => "`5w open 1`",
        false => "`5w reject 1 <reason>`",
    };
    if accepted {
        r.ok(&r.main, &["accept", "1"]);
    }
    let before = tip_of(&r, "s/r");
    let err = r.refuses(&r.main, &["ship", "s/r", "--sync"]);
    assert!(
        err.contains(&format!("conflicts (aborted); to resolve it: {free}, `"))
            && !err.contains("by hand"),
        "{err}"
    );
    assert_eq!(err.trim().lines().count(), 1, "{err}");
    assert_eq!(tip_of(&r, "s/r"), before);
    let cmds: Vec<&str> = err.split('`').skip(1).step_by(2).collect();
    assert_eq!(cmds.len(), 4, "{err}");
    for (n, c) in cmds.iter().enumerate() {
        let args: Vec<&str> = c.split(' ').skip(1).collect();
        if n != 1 {
            r.ok(&r.main, &args);
            continue;
        }
        let err = r.refuses(&r.main, &args);
        assert!(err.contains("in conflict: README"), "{err}");
        std::fs::write(wt.join("README"), "both\n").unwrap();
    }
    r.ok(&r.main, &["ship", "s/r", "--sync"]);
    assert_eq!(r.git(&r.main, &["show", "main:README"]), "both");
}

#[test]
fn ship_sync_in_conflict_names_a_way_that_lands_a_submitted_branch() {
    ship_by_the_way_it_names("sync-way-submitted", false);
}

#[test]
fn ship_sync_in_conflict_names_a_way_that_lands_an_accepted_branch() {
    ship_by_the_way_it_names("sync-way-accepted", true);
}

#[test]
fn ship_sync_in_conflict_says_by_hand_where_wt_rebase_would_refuse() {
    let (r, wt) = conflicted("sync-way-none");
    r.ok(&r.main, &["add", "code"]);
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["wt", "new", "s/kid", "--from", "s/r"]);
    let err = r.refuses(&r.main, &["ship", "s/r", "--sync"]);
    assert!(
        err.contains("s/kid is stacked on s/r: the owner rebases s/r by hand in"),
        "{err}"
    );
    r.ok(&r.main, &["wt", "rm", "s/kid"]);
    r.git(&r.main, &["update-ref", "-d", "refs/heads/s/kid"]);
    let by_hand = |why: &str| {
        let err = r.refuses(&r.main, &["ship", "s/r", "--sync"]);
        assert!(err.contains("rebase by hand in"), "{why}: {err}");
    };
    // A hook `wt rebase` would not skip, and a filter it would not run.
    let hook = r.main.join(".git/hooks/post-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    write_script(&hook, "#!/bin/sh\nexit 0\n");
    by_hand("a hook");
    std::fs::remove_file(&hook).unwrap();
    std::fs::create_dir_all(r.main.join(".git/info")).unwrap();
    let attributes = r.main.join(".git/info/attributes");
    r.git(&r.main, &["config", "filter.f.clean", "cat"]);
    std::fs::write(&attributes, "own filter=f\n").unwrap();
    by_hand("a filter");
    std::fs::remove_file(&attributes).unwrap();
    // Nothing of that left, it names the way; not for a task in the archive.
    let err = r.refuses(&r.main, &["ship", "s/r", "--sync"]);
    assert!(err.contains("to resolve it: `5w reject 1"), "{err}");
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["archive"]);
    by_hand("archived");
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(
        err.contains("#1 is accepted on s/r at") && err.contains("unarchive #1"),
        "{err}"
    );
    std::fs::remove_file(r.root.join("config/5w/repos")).unwrap();
    let err = r.refuses(&r.main, &["ship", "s/r", "--sync"]);
    assert!(err.contains("rebase by hand in"), "{err}");
}

/// #276: what the refusal has the owner run, run as written, lands both branches.
#[test]
fn ship_sync_in_conflict_names_the_owners_way_for_a_branch_with_one_stacked_on_it() {
    let (r, wt) = conflicted("sync-way-stacked");
    r.ok(&r.main, &["wt", "new", "s/kid", "--from", "s/r"]);
    let kid = r.wt("s/kid");
    r.commit_in(&kid, "kid", "k\n");
    for (id, b) in [("1", "s/r"), ("2", "s/kid")] {
        r.ok(&r.main, &["add", b]);
        r.ok(&r.main, &["submit", id, b]);
    }
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(
        err.contains("where that conflicts the owner rebases them by hand"),
        "{err}"
    );
    let err = r.refuses(&r.main, &["ship", "s/r", "--sync"]);
    assert_eq!(err.trim().lines().count(), 1, "{err}");
    assert!(!err.contains("wt rebase"), "{err}");
    assert!(!git_may_conflict(&r, &wt, &["rebase", "main"]));
    std::fs::write(wt.join("README"), "both\n").unwrap();
    r.git(&wt, &["add", "README"]);
    r.git(&wt, &["-c", "core.editor=true", "rebase", "--continue"]);
    let cmd = err.split('`').nth(1).unwrap();
    let args: Vec<&str> = cmd.split(' ').skip(1).collect();
    assert_eq!(args[..3], ["rebase", "--onto", "s/r"], "{err}");
    r.git(&kid, &args);
    for (id, b) in [("1", "s/r"), ("2", "s/kid")] {
        r.ok(&r.main, &["submit", id, b]);
    }
    for b in ["s/r", "s/kid"] {
        r.ok(&r.main, &["ship", b, "--sync"]);
    }
    assert_eq!(r.git(&r.main, &["show", "main:README"]), "both");
    assert_eq!(r.git(&r.main, &["show", "main:kid"]), "k");
}

#[test]
fn wt_rebase_refuses_a_branch_others_are_stacked_on() {
    let (r, wt) = conflicted("rebase-children");
    let before = tip_of(&r, "s/r");
    r.ok(&r.main, &["wt", "new", "s/kid", "--from", "s/r"]);
    let err = r.refuses(&wt, &["wt", "rebase"]);
    assert!(err.contains("s/kid is stacked on s/r"), "{err}");
    r.ok(&r.main, &["wt", "new", "s/two", "--from", "s/r"]);
    let err = r.refuses(&wt, &["wt", "rebase"]);
    assert!(err.contains("s/kid, s/two are stacked on s/r"), "{err}");
    assert_eq!(tip_of(&r, "s/r"), before);
    // One that is gone, its record left behind, is no child.
    for b in ["s/kid", "s/two"] {
        r.git(
            &r.main,
            &["worktree", "remove", "--force", r.wt(b).to_str().unwrap()],
        );
        r.git(&r.main, &["update-ref", "-d", &format!("refs/heads/{b}")]);
    }
    let err = r.refuses(&wt, &["wt", "rebase"]);
    assert!(err.contains("in conflict: README"), "{err}");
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
fn wt_rebase_runs_nothing_git_config_names_and_moves_no_other_branch() {
    let (r, wt) = conflicted("rebase-shut");
    // A branch at a commit replayed, which `rebase.updateRefs` would move.
    r.git(&r.main, &["branch", "backup", "s/r~1"]);
    let backup = tip_of(&r, "backup");
    let mut markers = Vec::new();
    for (name, key) in [
        ("editor", "core.editor"),
        ("sequence", "sequence.editor"),
        ("fsmonitor", "core.fsmonitor"),
        ("extdiff", "diff.external"),
        ("textconv", "diff.d.textconv"),
        ("driverdiff", "diff.d.command"),
        ("merge", "merge.m.driver"),
        ("mergedefault", "merge.n.driver"),
        ("clean", "filter.f.clean"),
        ("smudge", "filter.f.smudge"),
    ] {
        let (script, marker) = tripwire(&r, name);
        r.git(&r.main, &["config", key, &script]);
        markers.push(marker);
    }
    r.git(&r.main, &["config", "merge.default", "n"]);
    r.git(&r.main, &["config", "rebase.updateRefs", "true"]);
    r.git(&r.main, &["config", "rebase.backend", "apply"]);
    r.git(&r.main, &["config", "commit.verbose", "true"]);
    r.git(&r.main, &["config", "commit.status", "true"]);
    let attributes = |text: &str| {
        std::fs::create_dir_all(r.main.join(".git/info")).unwrap();
        std::fs::write(r.main.join(".git/info/attributes"), text).unwrap();
    };
    attributes("* diff=d\n");
    for m in &markers {
        let _ = std::fs::remove_file(m); // the setup's own git may have run some
    }
    let ran = |when: &str| {
        for m in &markers {
            assert!(!m.exists(), "{} ran {when}", m.display());
        }
    };
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(err.contains("in conflict: README"), "{err}");
    ran("at the start");
    std::fs::write(wt.join("README"), "both\n").unwrap();
    // The caller's own file names the driver as well as git's would.
    std::fs::write(wt.join(".gitattributes"), "* diff=d\n").unwrap();
    r.ok(&r.main, &["wt", "rebase", "s/r", "--continue"]);
    ran("under --continue");
    assert_eq!(tip_of(&r, "backup"), backup);
    // A driver the attributes name is the owner's to run, never passed over.
    r.git(&r.main, &["config", "core.fsmonitor", "false"]);
    r.commit_in(&r.main, "more", "m\n");
    let before = tip_of(&r, "s/r");
    for (attr, says) in [
        ("README merge=m\n", "has merge=m"),
        ("README filter=f\n", "has filter=f"),
    ] {
        attributes(attr);
        let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
        assert!(err.contains(says), "{err}");
    }
    attributes("");
    // So is a hook, and a signature.
    let hook = r.main.join(".git/hooks/pre-rebase");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    write_script(&hook, "#!/bin/sh\nexit 0\n");
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(err.contains("the pre-rebase hook"), "{err}");
    std::fs::remove_file(&hook).unwrap();
    r.git(&r.main, &["config", "commit.gpgsign", "true"]);
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(err.contains("commit.gpgsign"), "{err}");
    assert_eq!(tip_of(&r, "s/r"), before);
}

#[test]
fn wt_rebase_meets_a_merge_driver_only_the_parent_names_with_a_conflict() {
    let r = Repo::new("rebase-driver");
    r.commit_in(&r.main, "f", "1\n2\n3\n4\n5\n6\n7\n8\n9\n");
    r.ok(&r.main, &["wt", "new", "s/r"]);
    let wt = r.wt("s/r");
    r.commit_in(&wt, "f", "one\n2\n3\n4\n5\n6\n7\n8\n9\n");
    r.commit_in(&r.main, "f", "1\n2\n3\n4\n5\n6\n7\n8\nnine\n");
    r.commit_in(&r.main, ".gitattributes", "f merge=m\n");
    let (script, marker) = tripwire(&r, "merge");
    r.git(&r.main, &["config", "merge.m.driver", &script]);
    harden(&r);
    // As text it would merge; the driver's answer is not made up.
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r"]);
    assert!(err.contains("in conflict: f;"), "{err}");
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r", "--continue"]);
    assert!(err.contains("f has merge=m"), "{err}");
    assert!(!marker.exists());
    r.ok(&r.main, &["wt", "rebase", "s/r", "--abort"]);
}

#[test]
fn wt_rebase_continue_refuses_a_rebase_with_a_command_to_run() {
    let (r, wt) = conflicted("rebase-exec");
    let (script, marker) = tripwire(&r, "exec");
    let before = tip_of(&r, "s/r");
    assert!(!git_may_conflict(
        &r,
        &wt,
        &["rebase", "-x", &script, "main"]
    ));
    std::fs::write(wt.join("README"), "both\n").unwrap();
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r", "--continue"]);
    assert!(
        err.contains("the step exec") && err.contains("--abort"),
        "{err}"
    );
    assert!(!marker.exists());
    r.ok(&r.main, &["wt", "rebase", "s/r", "--abort"]);
    assert_eq!(tip_of(&r, "s/r"), before);
    // One of the owner's own that only picks is continued.
    assert!(!git_may_conflict(&r, &wt, &["rebase", "main"]));
    std::fs::write(wt.join("README"), "both\n").unwrap();
    r.ok(&r.main, &["wt", "rebase", "s/r", "--continue"]);
    assert_eq!(r.git(&wt, &["show", "HEAD:README"]), "both");
}

#[test]
fn wt_rebase_continue_reads_no_file_outside_the_worktree() {
    let (r, wt) = stopped("rebase-escape");
    let secret = r.root.join("secret");
    std::fs::write(&secret, "s3cret\n").unwrap();
    let readme = wt.join("README");
    std::fs::remove_file(&readme).unwrap();
    std::os::unix::fs::symlink(&secret, &readme).unwrap();
    let err = r.refuses(&wt, &["wt", "rebase", "--continue"]);
    assert!(err.contains("points outside the worktree"), "{err}");
    std::fs::remove_file(&readme).unwrap();
    mkfifo(&readme);
    let args = ["wt", "rebase", "--continue"];
    let err = refusal(&r.cli_within(20, &wt, &args), &args);
    assert!(err.contains("README is not a regular file"), "{err}");
    std::fs::remove_file(&readme).unwrap();
    // A repository put in the worktree is not recorded, nor git run in it.
    let marker = fsmonitor_repo(&r, &wt.join("nested"));
    std::fs::write(&readme, "both\n").unwrap();
    let err = r.refuses(&wt, &args);
    assert!(err.contains("nested/ is a repository inside"), "{err}");
    assert!(!marker.exists(), "git ran in the nested repository");
    std::fs::remove_dir_all(wt.join("nested")).unwrap();
    r.ok(&wt, &args);
    assert_eq!(r.git(&wt, &["show", "HEAD~1:README"]), "both");
}

#[test]
fn wt_rebase_over_a_sandboxs_placeholder_leaves_the_branch_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("rebase-placeholder");
    r.ok(&r.main, &["wt", "new", "s/r"]);
    let wt = r.wt("s/r");
    r.commit_in(&wt, "own", "own\n");
    r.commit_in(&r.main, ".mcp.json", "{}\n");
    harden(&r);
    let before = tip_of(&r, "s/r");
    let stub = wt.join(".mcp.json");
    std::fs::write(&stub, "").unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o444)).unwrap();
    let err = r.refuses(&wt, &["wt", "rebase"]);
    assert!(
        err.contains("s/r is as it was") && err.contains(".mcp.json"),
        "{err}"
    );
    assert_eq!(tip_of(&r, "s/r"), before);
    assert_eq!(r.git(&wt, &["symbolic-ref", "HEAD"]), "refs/heads/s/r");
}

#[test]
fn wt_unstage_drops_what_is_staged_and_touches_no_file() {
    let (r, wt) = conflicted("unstage");
    // As a killed `5w commit` leaves it: staged, and the files changed since.
    std::fs::write(wt.join("README"), "staged\n").unwrap();
    std::fs::write(wt.join("new"), "new\n").unwrap();
    std::fs::remove_file(wt.join("own")).unwrap();
    r.git(&wt, &["add", "-A"]);
    std::fs::write(wt.join("README"), "later\n").unwrap();
    let err = r.refuses(&wt, &["commit", "-m", "m", "--all"]);
    assert!(
        err.contains("staged version that differs") && err.contains("`5w wt unstage s/r`"),
        "{err}"
    );
    let before = tip_of(&r, "s/r");
    let out = r.ok(&r.main, &["wt", "unstage", "s/r"]);
    assert!(out.contains("3 path(s) unstaged"), "{out}");
    assert_eq!(r.git(&wt, &["diff", "--cached", "--name-only"]), "");
    assert_eq!(
        r.git(&wt, &["status", "--porcelain", "--no-renames"])
            .trim(),
        "M README\n D own\n?? new"
    );
    let text = |f: &str| std::fs::read_to_string(wt.join(f)).unwrap();
    assert_eq!(text("README"), "later\n");
    assert_eq!(text("new"), "new\n");
    assert_eq!(tip_of(&r, "s/r"), before);
    r.ok(&wt, &["commit", "-m", "m", "--all"]);
    assert!(r.ok(&wt, &["wt", "unstage"]).contains("0 path(s)"));
    let err = r.refuses(&wt, &["wt", "unstage", "--force"]);
    assert!(err.contains("unknown flag --force"), "{err}");
    // A merge under way is the owner's.
    assert!(!git_may_conflict(&r, &wt, &["merge", "main"]));
    let err = r.refuses(&wt, &["wt", "unstage"]);
    assert!(err.contains("middle of a merge"), "{err}");
}

#[test]
fn wt_rebase_continue_never_runs_git_in_the_repository_a_submodule_gitfile_names() {
    let (r, wt, _) = worktree_with_submodule("rebase-sub");
    r.commit_in(&wt, "README", "ours\n");
    r.commit_in(&r.main, "README", "theirs\n");
    harden(&r);
    let err = r.refuses(&r.main, &["wt", "rebase", "core/thing"]);
    assert!(err.contains("in conflict: README;"), "{err}");
    std::fs::write(wt.join("README"), "both\n").unwrap();
    // Git's own `commit` would ask the submodule for its status there.
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let dotgit = wt.join("sub/.git");
    let kept = std::fs::read(&dotgit).unwrap();
    std::fs::write(
        &dotgit,
        format!("gitdir: {}\n", evil.join(".git").display()),
    )
    .unwrap();
    let args = ["wt", "rebase", "core/thing", "--continue"];
    let err = r.refuses(&r.main, &args);
    assert!(err.contains("submodule sub: its .git is not"), "{err}");
    assert!(!marker.exists(), "git ran in the submodule");
    std::fs::write(&dotgit, kept).unwrap();
    r.ok(&r.main, &args);
    assert!(!marker.exists());
}

/// The message of `rev` as git keeps it, and the size of the whole commit, which a
/// replay leaves alone: every header it changes keeps its length.
fn message(r: &Repo, wt: &Path, rev: &str) -> (String, String) {
    (
        r.git(wt, &["log", "-1", "--format=%an %at%n%B", rev]),
        r.git(wt, &["cat-file", "-s", rev]),
    )
}

#[test]
fn wt_rebase_keeps_every_message_byte_for_byte() {
    for cleanup in [None, Some("whitespace"), Some("strip"), Some("scissors")] {
        let r = Repo::new("rebase-message");
        r.ok(&r.main, &["wt", "new", "s/r"]);
        let wt = r.wt("s/r");
        r.commit_in(&r.main, "README", "theirs\n");
        harden(&r);
        if let Some(c) = cleanup {
            r.git(&r.main, &["config", "commit.cleanup", c]);
        }
        // The first stops at a conflict; git replays the two after it.
        let body = "# a line of the body  \n\n\n\tafter two blank ones\n# ----";
        for (file, subject) in [("README", "#12 first"), ("b", "#13 second"), ("c", "third")] {
            std::fs::write(wt.join(file), "ours\n").unwrap();
            r.ok(&wt, &["commit", "-m", subject, "-m", body, "--all"]);
        }
        let revs = ["HEAD~2", "HEAD~1", "HEAD"];
        let before = revs.map(|c| message(&r, &wt, c));
        assert!(
            before[0]
                .0
                .contains("#12 first\n\n# a line of the body  \n\n\n\tafter")
        );
        let err = r.refuses(&wt, &["wt", "rebase"]);
        assert!(err.contains("in conflict: README"), "{err}");
        std::fs::write(wt.join("README"), "both\n").unwrap();
        r.ok(&wt, &["wt", "rebase", "--continue"]);
        assert_eq!(revs.map(|c| message(&r, &wt, c)), before, "{cleanup:?}");
        assert_eq!(r.git(&wt, &["rev-parse", "HEAD~3"]), tip_of(&r, "main"));
    }
}

#[test]
fn wt_rebase_continues_its_own_rebase_where_the_owner_names_a_strategy() {
    let (r, wt) = conflicted("rebase-twohead");
    r.git(&r.main, &["config", "pull.twohead", "ort"]);
    let err = r.refuses(&wt, &["wt", "rebase"]);
    assert!(err.contains("in conflict: README"), "{err}");
    std::fs::write(wt.join("README"), "both\n").unwrap();
    let out = r.ok(&wt, &["wt", "rebase", "--continue"]);
    assert!(out.contains("2 commit(s)"), "{out}");
}

/// `git rebase main` in `wt`, killed by a hook `kind` holding `when`.
fn killed_by(r: &Repo, wt: &Path, kind: &str, when: &str) {
    let hooks = r.root.join(format!("killing-{kind}"));
    std::fs::create_dir_all(&hooks).unwrap();
    write_script(
        &hooks.join(kind),
        &format!("#!/bin/sh\n{when} && kill -9 $PPID\nexit 0\n"),
    );
    let path = format!("core.hooksPath={}", hooks.display());
    assert!(!git_may_conflict(r, wt, &["-c", &path, "rebase", "main"]));
}

#[test]
fn wt_rebase_killed_within_a_commit_names_only_abort_and_between_two_goes_on() {
    let r = Repo::new("rebase-killed");
    r.ok(&r.main, &["wt", "new", "s/r"]);
    let wt = r.wt("s/r");
    r.commit_in(&wt, "a", "a\n");
    r.commit_in(&wt, "b", "b\n");
    r.commit_in(&r.main, "trunk", "t\n");
    harden(&r);
    let before = tip_of(&r, "s/r");
    killed_by(&r, &wt, "prepare-commit-msg", "true");
    assert_eq!(r.git(&wt, &["diff", "--cached", "--name-only"]), "a");
    let err = r.refuses(&r.main, &["wt", "rebase", "s/r", "--continue"]);
    assert!(
        err.contains("changes left in it")
            && err.contains("`5w wt rebase s/r --abort`")
            && !err.contains("git commit")
            && !err.contains("--continue"),
        "{err}"
    );
    r.ok(&r.main, &["wt", "rebase", "s/r", "--abort"]);
    assert_eq!(tip_of(&r, "s/r"), before);
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    // The first commit made, the second not begun.
    let done = r.main.join(".git/worktrees/s-r/rebase-merge/done");
    let when = format!(
        "[ \"$1\" = committed ] && [ -s '{}' ] && grep -q ' HEAD$'",
        done.display()
    );
    killed_by(&r, &wt, "reference-transaction", &when);
    assert_eq!(r.git(&wt, &["log", "-1", "--format=%s"]), "edit a");
    assert_ne!(r.git(&wt, &["rev-parse", "HEAD"]), before);
    let out = r.ok(&r.main, &["wt", "rebase", "s/r", "--continue"]);
    assert!(out.contains("2 commit(s)"), "{out}");
    assert_eq!(r.git(&wt, &["log", "-2", "--format=%s"]), "edit b\nedit a");
    assert_eq!(r.git(&wt, &["rev-parse", "HEAD~2"]), tip_of(&r, "main"));
}

#[test]
fn wt_rebase_continue_never_records_what_is_left_beside_a_commit_git_is_to_try_again() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("rebase-retry");
    r.ok(&r.main, &["wt", "new", "s/r"]);
    let wt = r.wt("s/r");
    r.commit_in(&wt, "README", "ours\n");
    r.commit_in(&wt, ".mcp.json", "{}\n");
    r.commit_in(&r.main, "README", "theirs\n");
    harden(&r);
    r.refuses(&wt, &["wt", "rebase"]);
    std::fs::write(wt.join("README"), "both\n").unwrap();
    // A sandbox's placeholder in the way of the second commit.
    let stub = wt.join(".mcp.json");
    std::fs::write(&stub, "").unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o444)).unwrap();
    let args = ["wt", "rebase", "--continue"];
    let err = r.refuses(&wt, &args);
    assert!(err.contains(".mcp.json"), "{err}");
    std::fs::write(wt.join("stray"), "s\n").unwrap();
    let err = r.refuses(&wt, &args);
    assert!(err.contains("changes left in it"), "{err}");
    std::fs::remove_file(wt.join("stray")).unwrap();
    std::fs::remove_file(&stub).unwrap();
    let out = r.ok(&wt, &args);
    assert!(out.contains("2 commit(s)"), "{out}");
    assert_eq!(r.git(&wt, &["show", "HEAD:.mcp.json"]), "{}");
}

#[test]
fn wt_rebase_abort_leaves_a_new_file_the_next_run_asks_about() {
    let (r, wt) = stopped("rebase-abort-new");
    std::fs::write(wt.join("extra"), "e\n").unwrap();
    r.ok(&wt, &["wt", "rebase", "--abort"]);
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "?? extra");
    let err = r.refuses(&wt, &["wt", "rebase"]);
    assert!(
        err.contains("uncommitted files in") && err.contains(": extra;"),
        "{err}"
    );
}

#[test]
fn wt_rebase_continue_looks_for_markers_without_keeping_a_line_whole() {
    use std::io::Write;
    let (r, wt) = stopped("rebase-long-line");
    let sha = r.git(&wt, &["rev-parse", "--short", "REBASE_HEAD"]);
    // One line of 2 GB, holes, then the marker; 5w has 1 GB to run in.
    let mut f = std::fs::File::create(wt.join("README")).unwrap();
    f.set_len(2 << 30).unwrap();
    use std::io::Seek;
    f.seek(std::io::SeekFrom::End(0)).unwrap();
    write!(f, "\n>>>>>>> {sha} (edit README)\n").unwrap();
    drop(f);
    let mut c = Command::new("sh");
    c.args(["-c", "ulimit -v 1000000; exec \"$0\" wt rebase --continue"])
        .arg(bin5w())
        .current_dir(&wt);
    env(&mut c, &r.root);
    let err = refusal(&c.output().unwrap(), &["wt", "rebase", "--continue"]);
    assert!(err.contains("still holds the conflict's markers"), "{err}");
    // A long last line with no end to it is no marker.
    std::fs::write(wt.join("README"), "x".repeat(100_000)).unwrap();
    r.ok(&wt, &["wt", "rebase", "--continue"]);
}

#[test]
fn wt_rebase_continue_leaves_to_the_owner_a_rebase_that_does_more_than_pick() {
    let (r, wt) = conflicted("rebase-theirs");
    r.git(&r.main, &["branch", "side", "s/r~1"]);
    let before = tip_of(&r, "s/r");
    let edit = "sequence.editor=sed -i -e 1s/pick/edit/";
    let trailer = ["rebase", "--trailer", "Tested-by: t", "main"];
    for (args, says) in [
        (&trailer[..], "adds a trailer"),
        (&["rebase", "--apply", "main"], "begun with --apply"),
        (&["rebase", "--autostash", "main"], "holds a stash"),
        (&["rebase", "--update-refs", "main"], "moves other branches"),
        (&["rebase", "-s", "resolve", "main"], "a merge strategy"),
        (&["rebase", "--signoff", "main"], "it signs off"),
        (
            &["rebase", "--committer-date-is-author-date", "main"],
            "it sets the dates",
        ),
        (
            &["rebase", "--reset-author-date", "main"],
            "it sets the dates",
        ),
        (&["-c", edit, "rebase", "-i", "main"], "the step edit"),
    ] {
        // `rebase --trailer` is newer than the oldest git 5w runs on.
        let known = || {
            let o = Command::new("git").args(["rebase", "-h"]).output();
            String::from_utf8_lossy(&o.unwrap().stdout).contains("trailer <")
        };
        if args == trailer && !known() {
            continue;
        }
        let stash = args.contains(&"--autostash");
        if stash {
            std::fs::write(wt.join("own"), "dirt\n").unwrap();
        }
        assert!(!git_may_conflict(&r, &wt, args), "{args:?}");
        std::fs::write(wt.join("README"), "both\n").unwrap();
        let err = r.refuses(&r.main, &["wt", "rebase", "s/r", "--continue"]);
        assert!(
            err.contains(says) && err.contains("`5w wt rebase s/r --abort`"),
            "{args:?}: {err}"
        );
        r.ok(&r.main, &["wt", "rebase", "s/r", "--abort"]);
        assert_eq!(tip_of(&r, "s/r"), before, "{args:?}");
        if stash {
            assert_eq!(r.git(&wt, &["status", "--porcelain"]), " M own");
            r.git(&wt, &["checkout", "-q", "own"]);
        }
    }
}

/// Everything under `git` made unwritable, as a caller sees a `.git` its
/// sandbox mounts read-only; put back when dropped. Links are left alone.
fn sealed(git: &Path) -> Vec<ReadOnly> {
    let mut all = vec![];
    let mut dirs = vec![git.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let e = e.unwrap();
            let t = e.file_type().unwrap();
            if t.is_dir() {
                dirs.push(e.path());
            } else if t.is_file() {
                all.push(e.path());
            }
        }
        all.push(d);
    }
    for p in &all {
        assert!(
            p.symlink_metadata().is_ok(),
            "gone while sealing: {}",
            p.display()
        );
    }
    all.into_iter().map(ReadOnly::new).collect()
}

/// `script` under `sh` in `cwd`, as the caller runs git; whether it succeeded.
fn caller_sh(r: &Repo, cwd: &Path, script: &str) -> bool {
    let mut c = Command::new("sh");
    c.args(["-c", script]).current_dir(cwd);
    env(&mut c, &r.root);
    c.output().unwrap().status.success()
}

/// #267: the whole of a task with `.git` unwritable to the caller. Each of the
/// caller's steps runs with it sealed, so none needs a write there; it is
/// writable only around the 5w calls, which a sandbox lets out.
#[test]
fn a_task_goes_from_worktree_to_trunk_with_a_caller_who_never_writes_dot_git() {
    let r = Repo::new("ro-flow");
    // The trunk's commit below is plain git, whose maintenance would still be
    // writing in the background when the next seal goes on.
    r.git(&r.main, &["config", "maintenance.auto", "false"]);
    r.ok(&r.main, &["add", "code"]);
    harden(&r);
    let git = r.main.join(".git");
    r.ok(&r.main, &["wt", "new", "work/task-1"]);
    let wt = r.wt("work/task-1");
    let tip = || tip_of(&r, "work/task-1");
    let before = tip();
    {
        let _s = sealed(&git);
        std::fs::write(wt.join("README"), "ours\n").unwrap();
        std::fs::write(wt.join("new.txt"), "n\n").unwrap();
        // Reading works; nothing that writes does.
        let st = r.git(&wt, &["status", "--porcelain"]);
        assert!(st.contains("README") && st.contains("new.txt"), "{st}");
        assert!(r.git(&wt, &["diff"]).contains("+ours"));
        for w in [
            "git add new.txt",
            "git commit -qam m",
            "git stash",
            "git restore README",
        ] {
            assert!(!caller_sh(&r, &wt, w), "{w}");
        }
        assert_eq!(tip(), before);
    }
    r.ok(&r.main, &["commit", "work/task-1", "-m", "work", "--all"]);
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    {
        // Discard an edit: the file as HEAD has it, written by the caller.
        let _s = sealed(&git);
        std::fs::write(wt.join("README"), "scratch\n").unwrap();
        assert!(caller_sh(&r, &wt, "git show HEAD:README > README"));
        assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
        // A binary file, which a plain diff would not carry.
        std::fs::write(wt.join("extra"), b"\0\x01e\n").unwrap();
    }
    r.ok(&r.main, &["commit", "work/task-1", "-m", "extra", "--all"]);
    {
        // Undo that commit: its diff applied in reverse, to the files alone.
        let _s = sealed(&git);
        assert!(!caller_sh(&r, &wt, "git revert --no-edit HEAD"));
        assert!(!caller_sh(&r, &wt, "git diff HEAD~ HEAD | git apply -R"));
        assert!(caller_sh(
            &r,
            &wt,
            "git diff --binary --no-ext-diff HEAD~ HEAD | git apply -R"
        ));
        assert!(!wt.join("extra").exists());
    }
    r.ok(
        &r.main,
        &["commit", "work/task-1", "-m", "undo extra", "--all"],
    );
    assert_eq!(
        r.git(&wt, &["ls-files"]),
        r.git(&wt, &["ls-tree", "-r", "--name-only", "HEAD~2"])
    );
    // The trunk moves under it, on the same line.
    r.commit_in(&r.main, "README", "theirs\n");
    {
        // Git may exit 0 where it could not write its rebase's state: nothing moved.
        let _s = sealed(&git);
        let at = tip();
        caller_sh(&r, &wt, "git rebase main");
        assert_eq!(tip(), at);
        assert_eq!(
            r.git(&wt, &["symbolic-ref", "HEAD"]),
            "refs/heads/work/task-1"
        );
        assert!(!git.join("worktrees/work-task-1/rebase-merge").exists());
    }
    let err = r.refuses(&r.main, &["wt", "rebase", "work/task-1"]);
    assert!(err.contains("in conflict: README"), "{err}");
    {
        let _s = sealed(&git);
        assert!(r.git(&wt, &["status", "--porcelain"]).contains("README"));
        std::fs::write(wt.join("README"), "both\n").unwrap();
        assert!(!caller_sh(&r, &wt, "git add README"));
        caller_sh(&r, &wt, "git rebase --continue");
        assert!(r.git(&wt, &["ls-files", "-u"]).contains("README"));
        assert!(git.join("worktrees/work-task-1/rebase-merge").exists());
    }
    r.ok(&r.main, &["wt", "rebase", "work/task-1", "--continue"]);
    assert_eq!(r.git(&wt, &["rev-parse", "HEAD~3"]), tip_of(&r, "main"));
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
    r.ok(&r.main, &["submit", "1", "work/task-1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["ship", "work/task-1"]);
    assert_eq!(r.git(&r.main, &["show", "main:README"]), "both");
    assert_eq!(r.git(&r.main, &["show", "main:new.txt"]), "n");
    assert!(
        !r.git(&r.main, &["ls-tree", "--name-only", "main"])
            .contains("extra")
    );
    assert!(!wt.exists());
}

/// #267: a branch another command finds mid-rebase is finished by the command a
/// sandboxed caller can run, where that command runs.
#[test]
fn a_branch_found_mid_rebase_names_5w_wt_rebase_where_it_can_run() {
    let (r, _wt) = stopped("rebase-busy-names");
    let err = r.refuses(&r.main, &["ship", "s/r"]);
    assert!(
        err.contains("s/r is mid-rebase in ")
            && err.contains("`5w wt rebase s/r --continue` or `5w wt rebase s/r --abort`")
            && !err.contains("git rebase"),
        "{err}"
    );
    assert_eq!(err.trim().lines().count(), 1, "{err}");
    // A worktree those commands do not act in (outside the worktree root): git's own.
    let out_wt = r.root.join("elsewhere");
    r.git(
        &r.main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "o/r",
            out_wt.to_str().unwrap(),
            "s/r~0",
        ],
    );
    git_may_conflict(&r, &out_wt, &["rebase", "main"]);
    let err = r.refuses(&r.main, &["ship", "o/r"]);
    assert!(
        err.contains("o/r is mid-rebase in ")
            && err.contains("`git rebase --continue` or `git rebase --abort`")
            && !err.contains("wt rebase"),
        "{err}"
    );
    git_may_conflict(&r, &out_wt, &["rebase", "--abort"]);
    // Unhardened that command refuses, so git's own is named.
    std::fs::remove_file(r.root.join("config/5w/repos")).unwrap();
    let err = r.refuses(&r.main, &["ship", "s/r"]);
    assert!(
        err.contains("`git rebase --continue` or `git rebase --abort`")
            && !err.contains("5w wt rebase"),
        "{err}"
    );
    // The command it named for s/r, hardened, does end it.
    harden(&r);
    r.ok(&r.main, &["wt", "rebase", "s/r", "--abort"]);
    let err = r.refuses(&r.main, &["ship", "s/r"]);
    assert!(!err.contains("mid-rebase"), "{err}");
}
